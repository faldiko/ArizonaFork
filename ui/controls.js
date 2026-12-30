'use strict';

const buildList=()=>cfg?.builds||[];
const currentBuild=()=>buildList().find(b=>b.active)||{name:'Основная',path:cfg?.path};
const buildLocked=()=>isActive()||gameRunning||updating||pluginBusy;
let plugins=[], pluginGroup='all', pluginBusy=false;
let availableUpdate=null, updating=false, checkingUpdate=false, offeredVersion='', updatePending=false;

function renderBuildBar(){
 const selected=currentBuild(), btn=$('buildSelect');
 if(btn.dataset.name!==selected.name){
  btn.dataset.name=selected.name;
  btn.innerHTML=icon('layers')+`<span class="build-description"><small>Сборка</small><b>${esc(selected.name)}</b></span>`+icon('down');
 }
 const path=selected.path||'Мои сборки';
 if(btn.title!==path)btn.title=path;
 const busy=updating||pluginBusy;
 if(btn.disabled!==busy)btn.disabled=busy;
 const manage=$('manageBuild'), blocked=busy||!!job&&!playing&&job!=='check';
 if(manage.disabled!==blocked)manage.disabled=blocked;
}

function refreshBuildLocks(){
 const dialog=$('dialog');
 if(dialog.open&&dialog.dataset.mode==='builds'&&dialog.dataset.locked!==String(buildLocked()))buildsBox();
}

function buildsBox(){
 const locked=buildLocked();
 const rows=buildList().map((b,index)=>{
  const attrs=`data-id="${index}" ${locked?'disabled':''}`;
  const pick=`<span class="build-icon">${icon(b.active?'check':'folder')}</span>
    <span class="build-description"><b>${esc(b.name)}</b><small title="${esc(b.path)}">${esc(b.path)}</small></span>`;
  return `<div class="build-row ${b.active?'selected':''}">
   ${button('selectBuild',pick,'','build-main',`${attrs} ${b.active?'aria-current="true"':''}`)}
   ${b.active?'<span class="chosen">Выбрана</span>':''}
   ${button('renameBuild','','edit','utility',`${attrs} aria-label="Переименовать" title="Переименовать"`)}
   ${b.primary?button('folder','','folder','utility',`title="Открыть папку" aria-label="Открыть папку" ${b.active?'':'hidden'}`):
     button('forgetBuild','','trash','utility danger',`${attrs} title="Убрать из списка" aria-label="Убрать из списка"`)}
  </div>`;
 }).join('');
 const hint=locked?(gameRunning||playing?'Закройте игру, чтобы сменить сборку.':'Дождитесь окончания операции.'):'Выберите готовую игру или пустую папку для установки.';
 modal('Мои сборки',`<div class="build-list">${rows}</div><div class="build-actions"><span class="small">${hint}</span>
   ${button('pick','Добавить сборку','plus','primary',locked?'disabled':'')}</div>`);
 $('dialog').classList.add('build-dialog');
 $('dialog').dataset.mode='builds';
 $('dialog').dataset.locked=String(locked);
}

function renameBox(index){
 const b=buildList()[index];
 if(!b)return;
 modal('Название сборки',`<input id="buildName" aria-label="Название сборки" maxlength="40" spellcheck="false" value="${esc(b.name)}"><p class="small">${esc(b.path)}</p>`,
  button('builds','Назад')+button('saveBuild','Сохранить','','primary',`data-id="${index}"`));
 const input=$('buildName');
 input.focus();input.select();
 input.onkeydown=e=>{if(e.key==='Enter'&&!e.isComposing){e.preventDefault();$('dialog').querySelector('[data-act=saveBuild]').click()}};
}

function showManager(){
 if(pluginBusy||updating||job&&!playing&&job!=='check')return;
 const build=currentBuild();
 plugins=[];pluginGroup='all';
 modal('Управление сборкой',`<div class="manager-head">
   <span class="build-icon">${icon('layers')}</span><span class="build-description"><b>${esc(build.name)}</b>
    <small title="${esc(cfg.path)}">${esc(cfg.path||build.path)}</small></span>
   ${button('folder','Папка','folder','soft',cfg.pathError?'disabled':'')}
   ${button('loadPlugins','','refresh','utility','title="Обновить список" aria-label="Обновить список"')}</div>
  <div class="manager-filter">
   <div id="pluginGroups" role="group" aria-label="Тип файлов">
    ${[['all','Все'],['asi','ASI'],['lua','Lua']].map(([key,title])=>button('pluginGroup',`${title}<span data-count="${key}"></span>`,'','',`data-id="${key}" aria-pressed="${key==='all'}"`)).join('')}
   </div>
   <label class="search">${icon('search')}<input type="search" id="pluginSearch" placeholder="Поиск по названию" aria-label="Поиск по названию" spellcheck="false"></label>
  </div>
  <div id="pluginNote" role="status" hidden></div>
  <div id="pluginList" class="plugin-list"></div>
  <div class="manager-bottom"><span id="pluginStats"></span><span id="pluginHint"></span></div>`);
 $('dialog').classList.add('manager');
 $('dialog').dataset.mode='plugins';
 let frame;
 $('pluginSearch').oninput=()=>{
  cancelAnimationFrame(frame);
  if(plugins.length<100)renderPlugins();
  else frame=requestAnimationFrame(renderPlugins);
 };
 loadPlugins();
}

function loadPlugins(){
 if(pluginBusy)return;
 $('pluginList').innerHTML='<div class="empty">Читаем папку сборки…</div>';
 if(cfg.pathError){pluginReply({error:cfg.pathError});return}
 if(job==='check')return;
 pluginBusy=true;
 $('dialog').querySelector('[data-act=loadPlugins]').disabled=true;
 send('plugins',{path:cfg.path});
}

function renderPluginState(){
 if(!$('pluginStats'))return;
 const running=playing||gameRunning;
 const count=plugins.reduce((sum,p)=>sum+Number(p.enabled),0);
 $('pluginStats').textContent=`Включено ${count} из ${plugins.length}`;
 $('pluginHint').textContent=running?'Для изменений закройте игру':!status?.installed?'Игра не установлена':'Изменения применятся при запуске игры';
 const list=$('pluginList');
 if(list.dataset.locked===String(running||!status?.installed))return;
 list.dataset.locked=String(running||!status?.installed);
 $('pluginList').querySelectorAll('[data-act=togglePlugin]').forEach(btn=>{
  btn.disabled=running||!status?.installed||!!plugins[Number(btn.dataset.id)]?.blocked;
 });
}

function renderPlugins(){
 if(!$('pluginList'))return;
 const search=$('pluginSearch').value.toLowerCase().trim();
 const counts={all:plugins.length,asi:0,lua:0}, groups={asi:[],lua:[]};
 plugins.forEach((plugin,index)=>{
  const {name,enabled,kind,blocked}=plugin;
  counts[kind]++;
  if((pluginGroup!=='all'&&pluginGroup!==kind)||!name.toLowerCase().includes(search))return;
  const details=blocked?`<small class="plugin-warning">${esc(blocked)}</small>`:'';
  groups[kind].push(`<div class="plugin-item" data-on="${enabled}">
    <span class="file-icon ${kind}">${icon(kind==='lua'?'code':'puzzle')}</span>
    <div class="build-description"><b title="${esc(name)}">${esc(name)}</b>${details}</div>
    <small class="plugin-size">${bytes(plugin.size)}</small>
    ${button('togglePlugin',`<span>${enabled?'Включён':'Выключен'}</span><i></i>`,'','switch',
      `role="switch" aria-label="${esc(name)}" aria-checked="${enabled}" data-id="${index}" ${blocked?'disabled':''}`)}
  </div>`);
 });
 $('pluginGroups').querySelectorAll('button').forEach(el=>{
  el.setAttribute('aria-pressed',el.dataset.id===pluginGroup);
  el.querySelector('span').textContent=counts[el.dataset.id];
 });
 const markup=Object.entries(groups).filter(([,items])=>items.length).map(([key,items])=>
  `<div class="plugin-section"><strong>${key==='asi'?'ASI':'Lua'}</strong>${key==='asi'?'Корень игры':'moonloader'}</div>${items.join('')}`).join('');
 const empty=search?'По этому запросу ничего не найдено':pluginGroup==='asi'?'В корне игры нет ASI':pluginGroup==='lua'?'В moonloader нет Lua':'Плагинов и скриптов пока нет';
 $('pluginList').innerHTML=markup||`<div class="empty plugin-empty">${icon('puzzle')}<b>${empty}</b><span>${search?'Измените запрос или выберите другой тип файлов.':'ASI ищем в корне игры, Lua и LUAC — в папке moonloader.'}</span></div>`;
 const list=$('pluginList');
 delete list.dataset.locked;
 list.scrollTop=0;
 list.onscroll=()=>list.classList.toggle('more',list.scrollTop+list.clientHeight+3<list.scrollHeight);
 list.onscroll();
 renderPluginState();
}

function pluginReply(m){
 pluginBusy=false;
 renderBuildBar();
 if($('dialog').dataset.mode!=='plugins'||!$('dialog').open)return;
 $('dialog').querySelector('[data-act=loadPlugins]').disabled=false;
 const note=$('pluginNote');
 note.hidden=!m.error;
 note.textContent=m.error||'';
 if(m.items){
  plugins=m.items;renderPlugins();
 }else if(m.name){
  const i=plugins.findIndex(item=>item.name===m.name);
  if(i<0){loadPlugins();return}
  plugins[i].enabled=m.enabled;
  const el=$('pluginList').querySelector(`[data-act="togglePlugin"][data-id="${i}"]`);
  if(el){
   el.setAttribute('aria-checked',m.enabled);
   el.querySelector('span').textContent=m.enabled?'Включён':'Выключен';
   el.closest('.plugin-item').dataset.on=m.enabled;
  }
  renderPluginState();
 }else if(m.error){
  if(!plugins.length)$('pluginList').replaceChildren();
  else renderPlugins();
 }
 $('pluginList').querySelectorAll('[aria-busy]').forEach(el=>el.removeAttribute('aria-busy'));
}

function updatePanel(){
 if(!$('updatePanel'))return;
 const text=checkingUpdate?'Проверяем…':availableUpdate?`Доступна версия ${availableUpdate.version}`:'Проверить обновления';
 $('updatePanel').innerHTML=button(availableUpdate?'showUpdate':'checkUpdate',esc(text),availableUpdate?'download':'refresh',
  availableUpdate?'soft has-update':'soft',checkingUpdate||updating?'disabled':'');
}

function suggestUpdate(){
 if(!availableUpdate||!updatePending||!cfg||cfg.testing||(!status&&!failure)||buildLocked()||
    $('dialog').open||document.hidden)return;
 showUpdate();
}

function showUpdate(){
 if(!availableUpdate)return;
 updatePending=false;
 offeredVersion=availableUpdate.version;
 const locked=buildLocked();
 modal('Обновление лаунчера',`<div class="release-card"><img src="/logo.png" alt="">
    <div><small>Arizona Fork</small><div class="version-line">${esc(cfg.version)}${icon('next')}<strong>${esc(availableUpdate.version)}</strong></div></div>
    <span class="release-size">${bytes(availableUpdate.size)}</span></div>
    <p>${locked?'Завершите текущую операцию и закройте игру перед обновлением.':'Лаунчер скачает обновление и перезапустится. Настройки и сборки сохранятся.'}</p>`,
    button('later','Позже')+button('installUpdate','Обновить','download','primary',locked?'disabled':''));
 $('dialog').dataset.mode='update';
}

function updateReply(m){
 checkingUpdate=false;
 if(m.error){
  updatePanel();
  if(m.manual)error(m.error);
  return;
 }
 availableUpdate=m.release;
 updatePending=!!availableUpdate&&availableUpdate.version!==offeredVersion;
 updatePanel();
 if(m.manual){
  if(availableUpdate){if($('dialog').open)updatePending=true;else showUpdate()}
  else toast('Установлена последняя версия Arizona Fork');
 }else suggestUpdate();
}

function startUpdate(){
 if(!availableUpdate||updating)return;
 if(buildLocked()){showUpdate();return}
 updating=true;
 modal('Обновление лаунчера',`<div class="release-card"><img src="/logo.png" alt=""><div class="grow">
  <strong>Arizona Fork ${esc(availableUpdate.version)}</strong><small id="updateStatus">Подключаемся к GitHub…</small></div></div>
  <div class="bar update-bar"><i id="updateBar"></i></div>`,button('cancelUpdate','Отменить'));
 $('dialog').dataset.mode='downloading';
 $('dialog').querySelector('.close').hidden=true;
 send('installUpdate',{version:availableUpdate.version});
}

function updateError(text){
 updating=false;updatePanel();
 modal('Обновление не установлено',`<p>${esc(text)}</p>`,button('later','Позже')+button('checkUpdate','Проверить снова','refresh','primary'));
}

function controlAction(a,b,k,id){
 switch(a){
  case 'builds':buildsBox();return;
  case 'selectBuild':
   if(buildList()[id]?.active){$('dialog').close();return}
   send(a,{index:id});return;
  case 'renameBuild':renameBox(id);return;
  case 'saveBuild':{
   const name=$('buildName').value.trim();
   if(!name){$('buildName').focus();return}
   send('renameBuild',{index:id,name});return;
  }
  case 'forgetBuild':{
   const build=buildList()[id];
   confirmBox('Убрать сборку из списка?',`<p>Файлы «${esc(build.name)}» останутся на диске.${build.active?' Выбранной станет основная папка.':''}</p><div class="path">${esc(build.path)}</div>`,'Убрать из списка',()=>send('forgetBuild',{index:id}));return;
  }
  case 'manageBuild':showManager();return;
  case 'loadPlugins':loadPlugins();return;
  case 'pluginGroup':pluginGroup=k;renderPlugins();return;
  case 'togglePlugin':{
   if(buildLocked()||!plugins[id]||plugins[id].blocked)return;
   pluginBusy=true;
   b.setAttribute('aria-busy','true');
   send(a,{name:plugins[id].name,enabled:!plugins[id].enabled,path:cfg.path});return;
  }
  case 'later':$('dialog').close();return;
  case 'checkUpdate':
   if($('dialog').open)$('dialog').close();
   checkingUpdate=true;updatePanel();send(a);return;
  case 'showUpdate':showUpdate();return;
  case 'installUpdate':startUpdate();return;
  case 'cancelUpdate':
   send(a);updating=false;$('dialog').close();updatePanel();return;
 }
}
