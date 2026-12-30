//! Parse the public tree used by both game and mod CDNs into a deterministic
//! plan. Remote names and installation names are deliberately kept separate.
use crate::{config::Game, paths};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const MAX_FILES: usize = 60_000;
const MAX_TOTAL: u64 = 128 * 1024 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct Tree {
    data: Vec<Node>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Dir,
    File,
    Check,
    Res,
    Delete,
}

#[derive(Debug, Deserialize)]
struct Node {
    #[serde(rename = "type")]
    kind: Kind,
    name: String,
    #[serde(default)]
    data: Vec<Node>,
    size: Option<u64>,
    hash: Option<String>,
    #[serde(default)]
    date_change: Option<u64>,
    variant_tag: Option<String>,
    install_as: Option<String>,
    #[serde(default)]
    pure: bool,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub local: String,
    pub remote: String,
    pub size: u64,
    pub hash: String,
    pub user_file: bool,
    pub check: bool,
}

#[derive(Debug, Default, Clone)]
pub struct Manifest {
    pub files: Vec<Entry>,
    pub directories: Vec<String>,
    pub deletions: BTreeMap<String, Option<u64>>,
    pub pure_dirs: Vec<String>,
    pub bytes: u64,
    pub updated: u64,
}

pub fn hash_ok(hash: &str) -> bool {
    hash.len() == 32 && hash.bytes().all(|v| v.is_ascii_hexdigit())
}

impl Manifest {
    pub fn parse(bytes: &[u8], game: Game, future: bool, is_mod: bool) -> Result<Self> {
        let tree: Tree = serde_json::from_slice(bytes).context("Неверный формат списка файлов")?;
        let variant = if future { "future" } else { "default" };
        let mut out = Manifest::default();
        let mut seen = BTreeSet::new();
        out.walk(&tree.data, ("", ""), variant, &mut seen, 0)?;
        ensure!(!out.files.is_empty(), "Сервер прислал пустой список файлов");
        if !is_mod {
            ensure!(
                out.files
                    .iter()
                    .any(|e| e.local.eq_ignore_ascii_case(game.executable()) && e.size > 0),
                "В списке нет исполняемого файла игры"
            );
        }
        // A live entry always wins over an obsolete record of the same name.
        out.deletions
            .retain(|p, _| !seen.contains(&p.to_lowercase()));
        Ok(out)
    }

    fn walk(
        &mut self,
        nodes: &[Node],
        prefix: (&str, &str),
        variant: &str,
        seen: &mut BTreeSet<String>,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth <= 32, "Слишком много вложенных папок");
        for node in nodes {
            if let Some(tag) = &node.variant_tag
                && tag != variant
            {
                continue;
            }
            let name = node.install_as.as_deref().unwrap_or(&node.name);
            ensure!(
                paths::name_ok(name) && paths::name_ok(&node.name),
                "Некорректное имя в списке файлов"
            );
            let local = format!("{}{}", prefix.0, name);
            let remote = format!("{}{}", prefix.1, node.name);
            paths::relative(&local)?;
            paths::relative(&remote)?;
            if matches!(node.kind, Kind::Delete) {
                self.deletions.insert(local, node.date_change);
                continue;
            }
            ensure!(
                seen.len() < MAX_FILES && seen.insert(local.to_lowercase()),
                "Повторяющийся путь или слишком большой список файлов ({local})"
            );
            if matches!(node.kind, Kind::Dir) {
                self.directories.push(local.clone());
                if node.pure {
                    self.pure_dirs.push(local.clone());
                }
                self.walk(
                    &node.data,
                    (&format!("{local}/"), &format!("{remote}/")),
                    variant,
                    seen,
                    depth + 1,
                )?;
                continue;
            }
            ensure!(node.data.is_empty(), "Некорректная запись {local}");
            let size = node.size.context("Нет размера файла")?;
            let hash = node
                .hash
                .as_deref()
                .context("Нет контрольной суммы")?
                .to_ascii_lowercase();
            ensure!(
                hash_ok(&hash),
                "Неверная контрольная сумма в описании {local}"
            );
            self.bytes = self
                .bytes
                .checked_add(size)
                .context("Некорректный размер загрузки")?;
            ensure!(
                self.bytes <= MAX_TOTAL,
                "Объём загрузки выходит за допустимые пределы"
            );
            self.updated = self.updated.max(node.date_change.unwrap_or(0));
            self.files.push(Entry {
                local,
                remote,
                size,
                hash,
                user_file: matches!(node.kind, Kind::Res),
                check: matches!(node.kind, Kind::Check),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn file(name: &str) -> serde_json::Value {
        json!({"type":"file","name":name,"size":1,"hash":"9dd4e461268c8034f5c8564e155c67a6"})
    }
    fn parse(data: serde_json::Value, future: bool) -> Result<Manifest> {
        Manifest::parse(
            json!({"data":data}).to_string().as_bytes(),
            Game::Arizona,
            future,
            false,
        )
    }
    #[test]
    fn maps_install_names_and_filters_variants() {
        let mut a = file("x_a");
        a["variant_tag"] = json!("default");
        a["install_as"] = json!("x");
        let mut b = file("x_b");
        b["variant_tag"] = json!("future");
        b["install_as"] = json!("x");
        let tree = json!([file("gta_sa.exe"),{"type":"dir","name":"models","data":[a,b]},
            {"type":"delete","name":"removed"}]);
        let m = parse(tree.clone(), true).unwrap();
        assert_eq!(m.files[1].local, "models/x");
        assert_eq!(m.files[1].remote, "models/x_b");
        assert_eq!(m.bytes, 2);
        assert!(m.deletions.contains_key("removed"));
        assert_eq!(parse(tree, false).unwrap().files[1].remote, "models/x_a");
    }
    #[test]
    fn rejects_bad_manifests() {
        for data in [
            json!([]),
            json!([file("x")]),
            json!([file("gta_sa.exe"), file("GTA_SA.exe")]),
            json!([file("gta_sa.exe"), file("../x")]),
            json!([file("gta_sa.exe"), file("a/b")]),
            json!([file("gta_sa.exe"),{"type":"check","name":"x","size":1}]),
        ] {
            assert!(parse(data, false).is_err());
        }
    }
}
