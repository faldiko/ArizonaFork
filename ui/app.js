
'use strict';
const $=id=>document.getElementById(id);
const send=(cmd, data={})=>window.ipc.postMessage(JSON.stringify({cmd,...data}));
const esc=v=>String(v??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const glyphs={
 layers:'m12 3 10 5-10 5L2 8ZM2 12l10 5 10-5M2 16l10 5 10-5',
 sliders:'M3 6h4m4 0h10M3 12h10m4 0h4M3 18h5m4 0h9M11 6a2 2 0 1 1-4 0 2 2 0 0 1 4 0Zm6 6a2 2 0 1 1-4 0 2 2 0 0 1 4 0Zm-5 6a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z',
 plus:'M12 4v16M4 12h16',trash:'M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7',
 search:'M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0Zm-2 5.5 5 5',
 code:'m7 7-5 5 5 5m10-10 5 5-5 5M14 4l-4 16',
 puzzle:'M4 4h6a2.5 2.5 0 1 1 5 0h5v6a2.5 2.5 0 1 0 0 5v5h-6a2.5 2.5 0 1 0-5 0H4v-6a2.5 2.5 0 1 0 0-5Z',
 home:'M3 10 12 3 21 10V21H15V14H9V21H3Z',box:'M12 2 22 7.5 12 13 2 7.5Z M2 7.5V17L12 22 22 17V7.5 M12 13V22M7 5 17 10.2',
 settings:'M9 3 10 1h4l1 3 3 1 3-1 2 4-2 2v4l2 2-2 4-3-1-3 1-1 3h-4l-1-3-3-1-3 1-2-4 2-2v-4L1 8l2-4 3 1 3-1ZM16 12a4 4 0 1 0-8 0 4 4 0 0 0 8 0Z',
 bell:'M5 10a7 7 0 1 1 14 0v4l2 4H3l2-4Zm5 11h4M12 3V1',
 user:'M16 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM4 21v-2a6 6 0 0 1 6-6h4a6 6 0 0 1 6 6v2Z',
 edit:'m4 16 12-12 4 4L8 20H4ZM14 6l4 4',close:'M5 5 19 19M19 5 5 19',minimize:'M4 12H20',maximize:'M5 5H19V19H5Z',
 globe:'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM2 12H22M12 2c-6 6-6 14 0 20 6-6 6-14 0-20Z',
 forum:'M3 4H21V17H11L5 21V17H3ZM7 9h10M7 13h6',send:'M2 10 22 3 18 21 10 16l-3 2 1-5L18 7 9 14Z',
 video:'M3 6Q12 4 21 6Q23 12 21 18Q12 20 3 18Q1 12 3 6ZM10 9 15 12 10 15Z',
 discord:'M8 5 4 6Q1 11 2 17l5 2 1-2M16 5l4 1q3 5 2 11l-5 2-1-2M6 16q6 3 12 0M6 7q6-2 12 0M8 12h.2M16 12h.2',
 next:'m9 6 6 6-6 6',prev:'m15 6-6 6 6 6',up:'m6 15 6-6 6 6',down:'m6 9 6 6 6-6',play:'M6 3 21 12 6 21Z',
 download:'M12 3V15M7 10 12 15 17 10M4 15V21H20V15',check:'m4 13 5 5L20 6',refresh:'M20 5V11H14M4 19V13H10M5 8a8 8 0 0 1 15 3M4 13a8 8 0 0 0 15 3',
 folder:'M2 5H10L12 8H22V20H2Z',alert:'M12 3 22 21H2ZM12 10V14M12 17V17.1',pause:'M8 5V19M16 5V19',
 star:'m12 2 3 6 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1Z',link:'M14 4H20V10M20 4 10 14M10 5H4V20H19V14',
 shield:'M12 2 21 6V12Q21 18 12 22 3 18 3 12V6ZM8 12l3 3 5-6',help:'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0ZM9 9a3 3 0 1 1 5 2l-2 2v1M12 17v.1'
};
function icon(k){return k==='vk'?'<b>VK</b>':`<svg viewBox="0 0 24 24" fill="${k==='play'?'currentColor':'none'}" stroke="currentColor" stroke-width="${k==='pause'?3:1.9}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${glyphs[k]||glyphs.link}"/></svg>`}
const button=(action,text,ico='',cl='soft',data='')=>`<button class="${cl}" data-act="${action}" ${data}>${ico?icon(ico):''}${text}</button>`;
const link=(url,title,ico,cl='circle',caption='')=>button("url",caption,ico,cl,`title="${esc(title)}" aria-label="${esc(title)}" data-url="${esc(url)}"`);
const fmt=n=>Number(n||0).toLocaleString('ru-RU');
const bytes=n=>n>=1073741824?`${(n/1073741824).toFixed(2)} ГиБ`:n>=1048576?`${(n/1048576).toFixed(1)} МиБ`:n>=1024?`${Math.ceil(n/1024)} КиБ`:`${n||0} Б`;
const names={arizona:'Arizona',arizona_staging:'Arizona · Тест',arizonav:'Arizona V'};
const source={arizona:['arizona-rp.com','arizona_rpcom','arizonastaterp','arizona-games'],arizonav:['arizona-v.com','arizona_v','arizona_v','arizona']};
const titleMap={home:['Главная','home'],mods:['Моды','box'],settings:['Настройки','settings']};
let gameRunning=false;
let cfg,prefs,game,p,page='home',job='',status=null,progress=null,failure='',paused=false,playing=false;
let servers={},theme={},mods=null,modsGame='',cached={},seen=0,timer,pendingConfirm,queuedCheck=false;
const base=()=>game==='arizona_staging'?'arizona':game;
const rows=()=>servers[game]||[];
const current=()=>rows().find(s=>s.number===p.server);
const isActive=()=>!!job||playing;
const saving=(refresh=false)=>send("save",{prefs,refresh});
function imgUrl(raw){
 try{
   if(!raw)return '';if(String(raw).startsWith('https://raw.githubusercontent.com/'))return new URL(raw).href;
   const u=new URL(String(raw),'https://rod-pc.react-group.tech/');
   if(u.protocol==='http:')u.protocol='https:';
   if(u.protocol!=='https:'||!/(^|\.)((react-group\.tech)|(az-ins\.com)|(rod-ins\.com)|(azresources\.cloud)|(azgames-cdn\.ru)|(arizona-five\.com))$/.test(u.hostname))return '';
   if(/(^|\.)((react-group\.tech)|(az-ins\.com)|(rod-ins\.com)|(azresources\.cloud)|(azgames-cdn\.ru))$/.test(u.hostname))return '/art?url='+encodeURIComponent(u.href);
   return u.href;
 }catch{return ''}
}
function image(raw,alt=''){const url=imgUrl(raw);return url?`<img loading="lazy" src="${esc(url)}" alt="${esc(alt)}">`:''}
function toast(text,ms=4000){
 clearTimeout(timer);$('toast').hidden=false;$('toast').textContent=text;
 reveal($('toast'));
 timer=setTimeout(()=>$('toast').hidden=true,ms);
}
function modal(title,body,foot='',wide=false){
 const el=$('dialog');
 el.dataset.mode='';
 el.className=wide?'wide':'';
 el.innerHTML=`<div class="top"><h2>${esc(title)}</h2>${button('dismiss','','close','close','aria-label="Закрыть"')}</div>${body}${foot?`<div class="foot">${foot}</div>`:''}`;
 if(!el.open)el.showModal();else reveal(el,8);
}
function confirmBox(title,body,ok,cb){
 pendingConfirm=cb;
 modal(title,body,button("dismiss","Отмена")+button("confirm",ok,'','primary'));
}
function error(text){modal("Не удалось выполнить действие",`<p>${esc(text)}</p>`,button("dismiss","Понятно"))}
function start(action,more={}){
 if(updating||pluginBusy)return;
 if(isActive()){if(action==='check')queuedCheck=true;else toast('Сначала завершите текущую операцию');return}
 if(action==='check'&&cfg.pathError){failure=cfg.pathError;renderFooter();suggestUpdate();return}
 job=action;failure='';paused=false;progress=null;renderFooter();
 send("job",{action,...more});
}
function renderHeader(){
 document.body.dataset.game=base();
 $('player').title=p.userName||'Менеджер ников';
 $('player').innerHTML=icon('user')+`<span>${esc(p.userName||'Ввести ник')}</span>`+icon('edit');
 const previousTab=$('nav').querySelector('.current')?.getBoundingClientRect();
 $('nav').innerHTML=Object.entries(titleMap).filter(([id])=>!(id==='mods'&&game==='arizona_staging')&&!(id==='mods'&&game==='arizonav'))
  .map(([id,[label,i]])=>button("page",label,i,id===page?'current':'',`data-id="${id}"`)).join('');
 const tab=$('nav').querySelector('.current');
 if(tab&&previousTab&&motionAllowed()){
  const current=tab.getBoundingClientRect();
  if(current.left!==previousTab.left)tab.animate([
   {transform:'translateX('+(previousTab.left-current.left)+'px) scaleX('+previousTab.width/current.width+')'},
   {transform:'none'}
  ],{pseudoElement:'::after',duration:350,easing:'cubic-bezier(.2,.8,.2,1)'});
 }
}
function themeArt(){
 const a=prefs.seasonalTheme?theme.projects?.[base()]:null;
 const bg=imgUrl(a?.bg),character=imgUrl(a?.character),logo=imgUrl(a?.logo);
 $('backdrop').style.backgroundImage=bg?`url("${bg}")`:'';
 $('silhouette').style.backgroundImage=character?`url("${character}")`:'';
 $('gameName').textContent=base()==='arizonav'?'ARIZONA V':'ARIZONA';
 if(($('wordmark').getAttribute("src")||'')!==logo){
  $('wordmark').hidden=true;$('gameName').hidden=false;
  const holder=$('wordmark').parentElement;
  holder.classList.remove('compact');
  $('wordmark').onload=()=>{
   const compact=$('wordmark').naturalWidth<1.6*$('wordmark').naturalHeight;
   holder.classList.toggle('compact',compact);
   $('wordmark').hidden=false;$('gameName').hidden=!compact;
  };
  if(logo)$('wordmark').src=logo;else $('wordmark').removeAttribute('src');
 }
}
function renderHome(){
 const count=rows().reduce((n,s)=>n+Number(s.online||0),0);
 $('online').innerHTML=rows().length?`<span class="dot"></span><strong>${fmt(count)}</strong> игроков онлайн <span class="divider"></span>${rows().length} ${plural(rows().length,'сервер','сервера','серверов')}${cached.servers?' · кеш':''}`:'Получаем список серверов…';
 $('social').innerHTML=(mods?.socials||[]).map(x=>link(x.url,x.title,x.icon||'link')).join('');
}
function plural(n,a,b,c){return n%100>=11&&n%100<=14?c:n%10===1?a:n%10>=2&&n%10<=4?b:c}
function avatar(s){return `<span class="avatar">${esc(s.number)}${image(s.icon)}</span>`}
const latency=new Map();
let lastPing=0,lastListPing=0;
function pingServers(all=false,force=false){
 if(!cfg||cfg.testing||document.hidden||playing||!rows().length)return;
 const now=Date.now();
 if(!force&&now-(all?lastListPing:lastPing)<15000)return;
 if(all)lastListPing=now;
 lastPing=now;
 send('ping',{all});
}
function pingMs(s){
 const item=latency.get(s.ip);
 return item&&Date.now()-item.at<90000?item.ms:null;
}
function pingLabel(s){
 const ms=pingMs(s);
 const tone=ms==null?'unknown':ms<80?'good':ms<150?'fair':'slow';
 return `<span class="latency ${tone}" title="Пинг до сервера (ICMP)">${ms==null?'—':ms===0?'&lt;1':ms} мс</span>`;
}
function serverText(s){return `<span class="servertext"><b>${esc(s.name)}</b><small>${s.maxplayers?`<i class="dot"></i>${fmt(s.online)} / ${fmt(s.maxplayers)}${s.queue>0?' · очередь '+fmt(s.queue):''}${pingLabel(s)}`:'Недоступен'}</small></span>`}
const motionAllowed=()=>!matchMedia('(prefers-reduced-motion: reduce)').matches;
function reveal(el, distance=12, delay=0){
 if(!el||!motionAllowed())return;
 el.getAnimations().filter(a=>a.id==='reveal').forEach(a=>a.cancel());
 el.animate([
  {opacity:0,transform:'translateY('+distance+'px)'},
  {opacity:1,transform:'translateY(0)'}
 ],{id:'reveal',duration:360,delay,fill:'backwards',easing:'cubic-bezier(.2,.8,.2,1)'});
}
function renderFooter(){
 renderBuildBar();
 const server=current();
 const setHtml=(el,html)=>{if(el._markup!==html){el.innerHTML=html;el._markup=html}};
 setHtml($('server'),server?avatar(server)+serverText(server)+icon('up'):icon("globe")+'Выбрать сервер'+icon('up'));
 let control="download",label="Установить",top='Игра не установлена',sub='',percent=0;
 if(status?.resumed&&!status.installed){
   label='Продолжить установку';top='Скачано '+bytes(status.resumed);sub=status.local?'Докачка с проверкой файлов':'Осталось '+bytes(status.missingBytes)+' из '+bytes(status.bytes);
   percent=status.local?0:100*status.resumed/status.bytes;
 }
 let buttonIcon='download',disabled=false;
 const phase=progress?.phase;
 if(playing||gameRunning){control='play';top='Игра запущена';sub='';percent=100;label='Закрыть';buttonIcon='close'}
 else if(job==='check'){top='Открываем сборку…';label='Подождите';control=buttonIcon='refresh';disabled=true}
 else if(job){
  control='refresh';percent=progress?.percent||0;
  top=paused?'Загрузка приостановлена':({download:'Загрузка',rehash:'Сверка с диском',check:'Проверка файлов',manifest:'Проверка обновлений',apply:'Применение изменений',drivers:'Установка компонентов',mods:'Проверка модов',launch:'Запуск игры',connect:'Подключение',ready:'Готово к игре'})[phase]||(job==='play'?'Запуск игры':'Подготовка');
  if(['check','download','rehash','apply'].includes(phase)&&progress.total)top+=' · '+Math.floor(percent)+'%';
  sub=phase==='rehash'?`Проверено ${bytes(progress.done)} · данные на диске`:phase==='download'&&progress.total?`${bytes(progress.done)} / ${bytes(progress.total)}${progress.speed&&!paused?' · '+bytes(progress.speed)+'/с':''}`:progress?.label||'Получаем список файлов';
  disabled=['apply','launch','drivers'].includes(phase);label=disabled?'Подождите':'Отменить';buttonIcon=disabled?'refresh':'close';
 }else if(failure){control='alert';top='Требуется внимание';sub=failure;label='Повторить';buttonIcon='refresh'}
 else if(status?.installed){
  {control='check';top='Готово к игре';sub='';percent=100;label='Играть';buttonIcon='play'}
 }else if(!status){top='Подключение';disabled=true;label='Загрузка';buttonIcon='refresh'}
 const running=playing||gameRunning;
 const pause=phase==='download'&&!!job&&!running;
 const root=$('progress');
 if(!root.firstChild)root.innerHTML='<button class="round"></button><div class="trackinfo"><strong></strong><small></small><div class="bar"><i></i></div></div>';
 const state=running?'running':job?(phase||job):failure?'error':status?.installed?'ready':status?.resumed?'resume':'empty';
 const changed=root.dataset.state!==state;
 root.dataset.state=state;
 root.querySelector('.bar').hidden=running||!(status?.resumed&&!job||job&&progress?.total);
 const indicator=root.firstChild;
 indicator.classList.toggle('busy',pause);
 indicator.dataset.act=pause?'pause':failure?'explain':'check';
 indicator.title=pause?(paused?'Продолжить':'Пауза'):failure?'Подробнее':'Обновить статус установки';
 indicator.disabled=running;
 if(running)indicator.title='';
 setHtml(indicator,running?'<span class="activity" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i></span>':icon(pause?(paused?'play':'pause'):control));
 root.querySelector('strong').textContent=top;
 const detail=root.querySelector('small');detail.textContent=sub;detail.title=sub;detail.hidden=!sub;
 root.querySelector('.bar i').style.width=Math.min(100,Math.max(0,percent))+'%';
 const play=$('play');
 play.disabled=disabled;
 play.classList.toggle('close-game',playing||gameRunning);
 play.classList.toggle('cancel',!!job&&!playing&&!gameRunning);
 play.classList.toggle('resume',label==='Продолжить установку');
 const previous=play._markup;
 setHtml(play,icon(buttonIcon)+'<span>'+esc(label)+'</span>');
 if(changed)reveal(root.querySelector('.trackinfo'),8);
 if(previous!==play._markup)reveal(play.querySelector('span'),6);
}
let renderedPage;
function render(){
 renderHeader();themeArt();renderHome();renderFooter();
 document.body.classList.toggle('inside',page!=='home');
 $('home').hidden=page!=='home';$('content').hidden=page==='home';
 if(page==='settings')renderSettings();
 if(page==='mods')renderMods();
 if(renderedPage!==page){
  renderedPage=page;
  const targets=page==='home'?'.identity':page==='settings'?'.settings .panel':'#content > *';
  document.querySelectorAll(targets).forEach((el,i)=>reveal(el,16,Math.min(i,4)*48));
 }
 
}


const options=[
 ['wideScreen','Широкий экран','Адаптация интерфейса и угла обзора под монитор.'],
 ['autoLogin','Автологин','Автоматический вход средствами игрового клиента.'],
 ['shitPc','Слабый ПК','Уменьшает детализацию и количество эффектов.'],
 ['oldResolution','Устаревшие разрешения','16-битный цвет для старых видеокарт.','arizona'],
 ['hdrResolution','Поддержка HDR','Для мониторов с HDR.','arizona'],
 ['grass','Дополнительная растительность','Более детальная трава и листва.','arizona'],
 ['newGraphics','Новые текстуры','Заменяет модели деревьев и оружия.','arizona'],
 ['preload','Предзагрузка','Заранее подгружает игровые модели.'],
 ['windowed','Запуск в окне','Отключает масштабирование во весь экран.'],
 ['authCef','Новая авторизация','Использовать обновлённый интерфейс входа.','arizona'],
 ['testBranch','Тестовая ветка','Отдельные файлы и серверы публичных тестов.','arizona']
];
function toggle(key,title,desc,on,scope='profile'){
 return `<label class="setting"><span>${esc(title)}<small>${esc(desc)}</small></span><input type="checkbox" data-key="${key}" data-scope="${scope}" ${on?'checked':''}></label>`;
}
function renderSettings(){
 const content=$('content'),last=content.scrollTop;
 const gameParams=options.filter(a=>!a[3]||a[3]===base()).map(([k,t,d])=>toggle(k,t,d,k==='testBranch'?game==='arizona_staging':p[k])).join('');
 content.innerHTML=`<div class="settings"><div class="stack">
  <article class="panel"><div class="row between"><h2>Настройки игры</h2><small>${esc(names[game])}</small></div>
  ${game==='arizonav'?'<p>Клиент RAGE MP управляет настройками GTA V.</p>':`<label class="setting">Оперативная память<select id="memory">${[1024,2048,3072,4096].map(m=>`<option value="${m}" ${m===p.memory?'selected':''}>${m} МБ</option>`).join('')}</select></label>${gameParams}`}</article>
  </div><div class="stack"><article class="panel"><h3>Файлы игры</h3><div class="path">${esc(cfg.pathError||cfg.path)}</div>
  <div class="row">${button("builds",`<span>${esc(currentBuild().name)}</span>${icon("down")}`,"layers","soft settings-build")}${button("folder","Открыть","folder","soft",cfg.pathError?'disabled':'')}</div>
  <p class="small" style="margin-top:1em">${status?`Свободно ${bytes(status.free)}`:'Игра устанавливается прямо в выбранную папку'}</p>
  <div class="row">${button("manageBuild","Управление сборкой","sliders")}${button("repair","Починить игру","shield")}${cfg.archive?button('archive','Архив','folder'):''}</div></article>
  <article class="panel"><h3>Лаунчер</h3>
  ${toggle('startup','Автозапуск с Windows','Открывать свёрнутым при входе в систему.',cfg.startup,'launcher')}
  ${toggle('seasonalTheme','Сезонное оформление','Фон и логотип из ленты проекта.',prefs.seasonalTheme,'launcher')}
  <label class="setting">Лимит, Мбит/с <small>0 — без ограничения</small><input type="number" min="0" max="10000" id="limit" style="width:7em" value="${prefs.limitMbps}"></label>
  </article>
  <article class="panel about"><div><h3>Arizona Fork · ${esc(cfg.version)}</h3><small>Независимый лаунчер</small></div><div id="updatePanel"></div></article>
  </div></div>`;
 updatePanel();
 content.scrollTop=last;
}
function nickBox(){
 modal('Менеджер ников',`<div class="alts">${[...new Set([p.userName,...prefs.nicknames])].filter(Boolean).map(n=>'<div class="row"><button class="soft fill" data-act="useNick" data-name="'+esc(n)+'">'+esc(n)+(n===p.userName?' ✓':'')+'</button>'+button('dropNick','','close','square','data-name="'+esc(n)+'" title="Забыть ник"')+'</div>').join('')}</div><input id="nick" placeholder="Имя_Фамилия" autocomplete="off" spellcheck="false" maxlength="20" value="${esc(p.userName)}"><p class="small" id="nickHint">От 3 до 20 символов. Латинские буквы, цифры и знак _.</p>`,button("dismiss","Отмена")+button('saveNick','Сохранить','','primary'));
 $('nick').focus();$('nick').select();
}
function saveNick(){
 const n=$('nick').value.trim();
 if(!/^[a-zA-Z0-9_]{3,20}$/.test(n)){$('nickHint').style.color='#ff947c';$('nick').focus();return}
 prefs.nicknames=[...new Set([n,p.userName,...prefs.nicknames])].filter(Boolean).slice(0,500);p.userName=n;saving();$('dialog').close();renderHeader();
}
let serverOnlyFav=false,sortBy='recommended';
function serverBox(){
 pingServers(true);
 modal('Выбор сервера',`<div class="row"><input id="findServer" class="fill" placeholder="Название или номер" spellcheck="false">${button('favoriteOnly','Избранное','star',`tab ${serverOnlyFav?'current':''}`)}<select id="sort"><option value="recommended">Рекомендации</option><option value="number">По номеру</option><option value="online">По онлайну</option><option value="ping">По пингу</option></select>${button('reloadServers','','refresh','square','title="Обновить"')}</div><div class="serverlist" id="serverlist"></div>`, '',true);
 $('findServer').oninput=serverList;
 $('sort').value=sortBy;
 $('sort').onchange=()=>{sortBy=$('sort').value;serverList()};
 serverList();$('findServer').focus();
}
function serverList(){
 const q=$('findServer').value.trim().toLowerCase().replace('#','');
 let array=rows().filter(s=>(!serverOnlyFav||p.favorites.includes(s.number))&&(s.name.toLowerCase().includes(q)||String(s.number)===q));
 if(sortBy==='number')array.sort((a,b)=>a.number-b.number);
 else if(sortBy==='ping')array.sort((a,b)=>(pingMs(a)??Infinity)-(pingMs(b)??Infinity));
 else if(sortBy==='online')array.sort((a,b)=>b.online-a.online);
 else array.sort((a,b)=>Number(p.favorites.includes(b.number))-Number(p.favorites.includes(a.number)));
 $('serverlist').innerHTML=array.map(s=>{
  const id=Number(s.number);
  return `<div class="serverrow ${p.server===id?'active':''}"><button data-act="server" data-id="${id}" class="choose" ${!s.maxplayers?'disabled':''}>${avatar(s)}${serverText({...s,name:`#${id}  ${s.name}`})}${s.experienceMultiplier>1?`<span class="mult">×${Number(s.experienceMultiplier)}</span>`:''}</button>${button('favorite','','star',`fav ${p.favorites.includes(id)?'on':''}`,`data-id="${id}" title="Избранное"`)}</div>`;
 }).join('')||'<div class="empty">Серверов нет</div>';
}
let modIndexRequest=0;
function renderMods(){
 $('content').innerHTML=`<div class="row between mod-tools"><h2>Моды</h2><label class="search">${icon("search")}<input type="search" id="findMod" placeholder="Название" aria-label="Название мода"></label>${button("reloadMods","","refresh","square",'title="Обновить" aria-label="Обновить каталог"')}</div><div id="modGrid"></div>`;
 $('findMod').oninput=modList;
 if(!mods||modsGame!==game)send('fetch',{key:'mods'});
 modList();
}
function allMods(){
 const list=(mods?.mods||[]).filter(x=>x.visible!==false);
 return [...list,...(status?.mods||[]).filter(old=>!list.some(m=>m.id===old.id))];
}
function modList(){
 if(!$('modGrid'))return;
 const query=$('findMod').value.trim().toLowerCase();
 if(status?.installed&&!status.mods){
  if(!status.indexRequest){
   status.indexRequest=++modIndexRequest;
   send('localMods',{requestId:status.indexRequest});
  }
  $('modGrid').innerHTML='<div class="empty">Читаем список установленных модов…</div>';
  return;
 }
 const installed=status?.mods||[];
 const list=allMods().filter(m=>String(m.title||'').toLowerCase().includes(query));
 $('modGrid').innerHTML=list.length?`<div class="mgrid">${list.map(m=>{
  const id=Number(m.id),old=installed.find(x=>x.id===id);
  return `<article class="mod">${image(m.image)}<div class="info"><small>${esc(m.author)} · v${esc(m.version)}</small><h3>${esc(m.title)}</h3><p>${esc(m.shortDescription)}</p><div class="row">${button('modInfo','Подробнее','','soft',`data-id="${id}"`)}${old?button('modRemove','Удалить','','soft warn',`data-id="${id}"`):''}${!old||String(m.version)!==old.version?button('modInstall',old?'Обновить':'Установить','','primary',`data-id="${id}"`):''}</div></div></article>`;
 }).join('')}</div>`:`<div class="catalog-empty"><div class="empty-box">${icon(query?"search":"box")}</div><h3>${query?"Ничего не найдено":mods?"Каталог пока пуст":"Загрузка каталога…"}</h3>${query?"Попробуйте другое название":mods?`<span>Локальные ASI и Lua доступны в управлении сборкой.</span>${button("manageBuild","Управление сборкой","sliders")}`:""}</div>`;
}
function primary(){
 if(playing||gameRunning){
  send('closeGame');
  return;
 }
 if(job){send('cancel');paused=false;toast('Отменяем операцию…',1600);return}
 if(failure||!status){start('check');return}
 if(!status.installed){
  if(status.local){start('preview');return}
  confirmBox(status.resumed?'Продолжить установку?':'Установка игры',`<p>${esc(names[game])} · Осталось скачать ${bytes(status.missingBytes)}${status.resumed?` · Скачано ${bytes(status.resumed)}`:""}</p><div class="path">${esc(cfg.path)}</div><p>Свободно ${bytes(status.free)}. Файлы будут загружены прямо в указанную папку.</p>`,status.resumed?'Продолжить установку':'Установить',()=>start('install'));return
 }

 if(!p.userName){nickBox();return}
 if(!current()?.maxplayers){serverBox();return}
  if(game==='arizona_staging'){
   confirmBox('Тестовый сервер','<p>Пароль сервера, если он задан. Он передаётся клиенту при запуске и не сохраняется. Не вводите пароль аккаунта.</p><input id="testPassword" type="password" maxlength="96" autocomplete="off" placeholder="Необязательно">','Играть',()=>{const password=$('testPassword').value;$('testPassword').value='';start('play',{password})});
  }
  else start("play");
}


function changeGame(id){
 if(buildLocked()){toast('Закройте игру и дождитесь окончания операции');return false}
 if(!names[id]||id===game)return false;
 prefs.active=id;page='home';saving(true);return true;
}
function action(b){
 const a=b.dataset.act,k=b.dataset.id,id=Number(k);
 switch(a){
  default:controlAction(a,b,k,id);break;
  case 'close':case 'minimize':case 'maximize':case 'folder':case 'pick':case 'defaultPath':send(a);break;
  case 'archive':send('folder',{archive:true});break;
  case 'url':send('url',{url:b.dataset.url});break;
  case 'project':changeGame(k);break;
  case 'page':page=k;$('content').scrollTop=0;render();break;
  case 'primary':primary();break;
  case 'explain':error(failure);break;
  case 'pause':paused=!paused;send('pause',{value:paused});renderFooter();break;
  case 'check':if(!isActive())start('check');break;
  case 'dismiss':$('dialog').close();break;
  case 'confirm':$('dialog').close();pendingConfirm?.();break;
  case 'nick':nickBox();break;
  case 'useNick':$('nick').value=b.dataset.name;saveNick();break;
  case 'dropNick':prefs.nicknames=prefs.nicknames.filter(n=>n!==b.dataset.name);if(p.userName===b.dataset.name)p.userName='';saving();renderHeader();nickBox();break;
  case 'saveNick':saveNick();break;
  case 'servers':serverBox();break;
  case 'server':p.server=id;saving();pingServers(false,true);$('dialog').close();renderFooter();break;
  case 'favorite':p.favorites=p.favorites.includes(id)?p.favorites.filter(x=>x!==id):[...p.favorites,id];saving();serverList();break;
  case 'favoriteOnly':serverOnlyFav=!serverOnlyFav;b.classList.toggle('current',serverOnlyFav);serverList();break;
  case 'reloadServers':lastListPing=0;send('fetch',{key:'servers'});break;
  case 'repair':
   if(!status?.installed){toast('Установите игру, чтобы выполнить восстановление');break}
   modal('Восстановление игры','<p>Проверка сверит контрольные суммы и заменит повреждённые файлы. Установленные моды и пользовательские настройки сохранятся.</p><p>Чистая установка восстановит стандартные файлы и переместит моды и лишние файлы в архив.</p>',
    button('reset','Чистая установка','','soft warn')+button('verify','Проверить и исправить','shield','primary'));break;
  case 'reset':confirmBox("Восстановить чистую игру?",'<p>Моды будут отключены. Дополнительные файлы сохранятся в архиве этой установки.</p>','Восстановить',()=>start('reset'));break;
  case 'verify':$('dialog').close();start('repair');break;
  case 'reloadMods':send('fetch',{key:'mods'});break;
  case 'modInfo':case 'modInstall':case 'modRemove':{
   const m=allMods().find(x=>x.id===id);if(!m)return;
   if(a==='modInfo'){modal(m.title,`<p>${esc(m.author)} · v${esc(m.version)}</p><p>${esc(m.description||m.shortDescription)}</p>${m.changes?`<h3>Что изменилось</h3><p>${esc(m.changes)}</p>`:''}`);break}
   if(!status?.installed){toast('Сначала установите игру');break}
   if(a==='modRemove'){confirmBox('Удалить мод?',`<p>${esc(m.title)} будет перенесён в архив. Лаунчер вернёт исходные файлы, если они сохранились.</p>`,'Удалить',()=>start(a,{id}));break}
   const deps=(m.dependencyModsIds||[]).map(d=>allMods().find(o=>o.id===d)?.title||d).join(', ');
   confirmBox(m.title,`<p>Мод из каталога проекта может содержать сторонний код. Устанавливайте его, только если доверяете автору.</p>${deps?`<p>Зависимости — ${esc(deps)}</p>`:''}`,'Установить',()=>start(a,{id}));break
  }
 }
}
document.addEventListener('click',e=>{const b=e.target.closest('button[data-act]');if(b&&!b.disabled)action(b)});
document.addEventListener('error',e=>{if(e.target instanceof HTMLImageElement)e.target.hidden=true},true);
document.addEventListener('contextmenu',e=>{if(e.target.tagName!=='INPUT')e.preventDefault()});
document.addEventListener('keydown',e=>{if(e.key==='Enter'&&e.target.id==='nick'){e.preventDefault();saveNick()}if(e.key==='Escape'&&!$('dialog').open&&page!=='home'){page='home';render()}});
$('dialog').addEventListener('click',e=>{if(!updating&&e.target===$('dialog')){const r=e.target.getBoundingClientRect();if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)e.target.close()}});
$('dialog').addEventListener('cancel',e=>{if(updating)e.preventDefault()});
$('dialog').addEventListener('close',()=>{
 setTimeout(()=>{
  const dialog=$('dialog');
  if(!dialog.open&&dialog.dataset.mode==='plugins'){
   plugins=[];dialog.replaceChildren();dialog.dataset.mode='';
  }
  suggestUpdate();
 },300)
});
document.addEventListener('visibilitychange',()=>{if(!document.hidden){if(cfg){renderFooter();pingServers(!!($('dialog').open&&$('serverlist')))}suggestUpdate()}});
$('head').onmousedown=e=>{if(!e.target.closest('button')&&e.button===0)send('drag')};
$('head').ondblclick=e=>{if(!e.target.closest('button'))send('maximize')};
document.addEventListener('change',e=>{
 const t=e.target,k=t.dataset.key;
 if(t.id==='limit'){prefs.limitMbps=Math.max(0,Math.min(10000,Math.round(Number(t.value)||0)));t.value=prefs.limitMbps}
 else if(t.id==='memory')p.memory=Number(t.value);
 else if(k==='startup'){send('startup',{value:t.checked});return}
 else if(k==='testBranch'){if(!changeGame(t.checked?'arizona_staging':'arizona'))t.checked=!t.checked;return}
 else if(k){
  if(t.dataset.scope==='launcher')prefs[k]=t.checked;else p[k]=t.checked;
  if(k==='seasonalTheme')themeArt();
  
 }else return;
 saving();
 if(k==='newGraphics')toast('Настройка применится при следующем запуске игры');
});
function selectDefault(){
 if(rows().length&&!current()){
  p.server=(rows().find(s=>s.maxplayers>0)||rows()[0]).number;
  saving();
 }
}
let tested=false;
function testReady(){
 if(!cfg?.testing||tested||!status||!rows().length)return;
 tested=true;
 const r={ok:true,servers:rows().length,files:status.count,bytes:status.bytes,screen:[innerWidth,innerHeight],nav:$('nav').childElementCount,project:game};
 try{
  nickBox();$('nick').value='Demo_Player';saveNick();nickBox();r.alt=$('dialog').querySelector('[data-act=useNick]')?.dataset.name==='Demo_Player';$('dialog').close();
  serverBox();r.serversInList=$('serverlist').childElementCount;$('dialog').close();
  page='settings';render();r.options=document.querySelectorAll('[data-scope=profile]').length;
  page='home';const localOnly=status.local;status={...status,local:false,bytes:1024,missingBytes:1024,missing:1};render();primary();r.installPrompt=$('dialog').open;$('dialog').close();
  const before=status;
  status={...before,installed:false,resumed:before.bytes-1000,missingBytes:1000};renderFooter();
  r.resume=$('play').textContent==='Продолжить установку'&&$('progress').textContent.startsWith('Скачано')&&$('head').contains($('nav'))&&!$('projects');
  const bar=$('progress').querySelector('.bar i');job='install';
  for(let i=1;i<=20;i++){progress={phase:'rehash',percent:i,done:i,total:100};renderFooter()}
  r.stable=bar===$('progress').querySelector('.bar i')&&$('progress').textContent.includes('Сверка с диском');
  job='';progress=null;status=before;renderFooter();
  status={...before,installed:true,missing:0,obsolete:0};renderFooter();
  r.ready=!$('progress').querySelector('small')?.textContent;
  status={...before,installed:true,missing:1,missingBytes:123};renderFooter();
  r.directPlay=localOnly&&$('play').textContent==='Играть'&&!$('dialog').open;
  status=before;renderFooter();
  gameRunning=true;renderFooter();
  r.closeGame=$('play').textContent==='Закрыть'&&!$('play').disabled&&$('play').classList.contains('close-game');
  gameRunning=false;playing=true;job='play';renderFooter();
  r.closeGame=r.closeGame&&!$('play').disabled&&!$('play').classList.contains('cancel')&&$('play').classList.contains('close-game');
  playing=false;job='';renderFooter();
  r.ok=r.closeGame&&r.ready&&r.directPlay&&r.resume&&r.stable&&r.alt&&r.nav===3&&r.options===11&&r.serversInList>0&&r.installPrompt;
 }catch(e){r.ok=false;r.error=String(e)}
 if(cfg.gallery){gallery(r);return}
 send('selfTest',{result:r});
}
let shotDone;
async function gallery(result){
 const wait=ms=>new Promise(r=>setTimeout(r,ms));
 const snap=async name=>{
   await wait(350);
   await new Promise(resolve=>{shotDone=resolve;send('capture',{name})});
 };
 await wait(5500);
 result.images=[...document.images].map(i=>[i.id||i.className,i.naturalWidth,i.naturalHeight]);
 await snap('home');
 serverBox();await snap('servers');$('dialog').close();
 page='settings';render();await snap('settings');
 page='mods';render();await wait(2500);await snap('mods');
 page='home';render();primary();await snap('install');
 send('selfTest',{result});
}
window.receive=m=>{
 if(m.event==='captured'){shotDone?.();return}
 if(m.event==='settings'){
  const first=!cfg;
  if($('dialog').dataset.mode==='builds')$('dialog').close();
  gameRunning=!!m.gameRunning;
  cfg=m;prefs=m.prefs;game=prefs.active;p=prefs.profiles[game];seen=m.seen;
  failure='';status=null;selectDefault();render();start("check");
  if(first&&!cfg.testing){
   setInterval(()=>{if(!document.hidden&&!playing&&!gameRunning&&!job)send('fetch',{key:'servers'})},60000);
  }
 }else if(m.event==='builds'){
  cfg.builds=m.builds;renderBuildBar();if(page==='settings')renderSettings();
  if($('dialog').open)buildsBox();
 }else if(m.event==='pings'){
  for(const item of m.items)latency.set(item.host,{ms:item.ms,at:Date.now()});
  if(m.game===game){renderFooter();if($('dialog').open&&$('serverlist'))serverList()}
 }else if(m.event==='localMods'){
  if(!status||status.indexRequest!==m.requestId)return;
  status.mods=m.items||[];
  if(m.error)toast('Не удалось прочитать список установленных модов');
  if(page==='mods')modList();
 }else if(m.event==='plugins'){pluginReply(m);suggestUpdate()}
 else if(m.event==='updateChecked'){updateReply(m)}
 else if(m.event==='updateProgress'&&updating){
  $('updateBar').style.width=(100*m.done/m.total)+'%';
  $('updateStatus').textContent=m.done===m.total?'Перезапускаем лаунчер…':bytes(m.done)+' / '+bytes(m.total);
  if(m.done===m.total)$('dialog').querySelector('[data-act=cancelUpdate]').disabled=true;
 }else if(m.event==='updateError'){updateError(m.error)}
 else if(m.event==='data'){
  cached[m.key]=m.cached;
  if(m.key==='mods'){if(m.game!==game)return;if(!m.data&&mods&&modsGame===game){toast(m.error);return}mods=m.data||{mods:[]};modsGame=game;renderHome();if(page==='mods')modList();if(m.cached)toast(m.data?'GitHub недоступен. Показан последний сохранённый каталог.':m.error);return}
  if(m.data){
   if(m.key==='servers'){servers=m.data;selectDefault();pingServers(!!($('dialog').open&&$('serverlist')));if($('dialog').open&&$('serverlist'))serverList();renderHome();renderFooter()}
   if(m.key==='theme'){theme=m.data;themeArt()}
  }else if(m.key==='servers'){$('online').textContent='Серверы временно недоступны'}
  testReady();
 }else if(m.event==='startup'){cfg.startup=m.value}
 else if(m.event==='progress'){progress=m;if(!document.hidden||cfg.testing)renderFooter()}
 else if(m.event==='gameRunning'&&gameRunning!==m.running){gameRunning=m.running;renderFooter();renderPluginState();refreshBuildLocks();suggestUpdate()}
 else if(m.event==='playing'){playing=true;renderFooter()}
 else if(m.event==='finished'){
  if(m.action==='play')gameRunning=false;
  job='';playing=false;paused=false;progress=null;
  if(m.cancelled){toast('Операция остановлена. Загруженные части сохранены.');if(m.action!=="check")queuedCheck=true;else if(!status)failure="Проверка отменена"}
  else if(m.error){if(m.action==='check'||!status)failure=m.error;else error(m.error);if(cfg.testing)send("selfTest",{result:{ok:false,error:m.error}})}
  else{
   if(m.value.preview){status=m.value.preview;renderFooter();primary();return}
   if(m.value.report){status=m.value.report}
   if(m.value.gameRunning)gameRunning=true;
   if(m.value.mods&&status)status.mods=m.value.mods;
   if(m.action!=='check'&&m.action!=='play')toast(({install:'Игра установлена',update:'Файлы обновлены',modInstall:'Мод установлен',modRemove:'Мод удалён',drivers:'Установка завершена'})[m.action]||`Проверка завершена. Заменено файлов — ${m.value.report?.changed||0}`);
  }
  renderFooter();
  if(page==='settings')renderSettings();
  if(page==='mods')modList();
  testReady();
  if(queuedCheck){queuedCheck=false;start('check')}
  refreshBuildLocks();
  if($('dialog').open&&$('dialog').dataset.mode==='plugins'){
   if(m.action==='check')loadPlugins();else renderPluginState();
  }
  suggestUpdate();
 }else if(m.event==='error'){
  if(m.cmd==='installUpdate'){updateError(m.error);return}
  if(m.cmd==='plugins'||m.cmd==='togglePlugin'){pluginReply(m);return}
  if(m.cmd==='job'){job='';renderFooter()}
  error(m.error)
 }
};
document.querySelectorAll('[data-icon]').forEach(b=>b.innerHTML=icon(b.dataset.icon));
$('manageBuild').insertAdjacentHTML('afterbegin',icon('sliders'));
send('init');

