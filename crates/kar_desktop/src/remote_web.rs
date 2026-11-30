//! Zero-dependency mobile & browser bidirectional remote companion served by Kwork's Axum host.
//!
//! Styled to mirror Kwork's monochrome architectural palette (light & dark), enabling phones and
//! remote browsers over LAN, Tailscale, or Cloudflare Tunnel to pair with a 6-digit ticket,
//! control live chats, approve permissions, browse/dispatch Agent Space issues, and clear Review Gates.

use axum::{
    http::header,
    response::{IntoResponse, Response},
};

pub(crate) async fn handle_remote_companion_page() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        REMOTE_COMPANION_HTML,
    )
        .into_response()
}

const REMOTE_COMPANION_HTML: &str = r##"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,maximum-scale=1,viewport-fit=cover">
<title>Kwork · Agent Space Remote</title>
<style>
:root{
  --bg:#fafafa;--surface:#fcfcfc;--card:#ffffff;--soft:#f4f4f5;--line:#e4e4e7;--line-strong:#d4d4d8;
  --ink:#18181b;--text:#3f3f46;--muted:#5f5f68;--primary:#1447e6;--on-primary:#ffffff;
  --green:#15803d;--green-bg:#dcfce7;--amber:#b45309;--amber-bg:#fef3c7;--red:#dc2626;--red-bg:#fee2e2;
  --blue-bg:#dbeafe;--purple:#7c3aed;--purple-bg:#f3e8ff;
}
@media (prefers-color-scheme:dark){
  :root{
    --bg:#050505;--surface:#09090b;--card:#0e0e11;--soft:#18181b;--line:#232329;--line-strong:#34343c;
    --ink:#f5f5f5;--text:#d4d4d8;--muted:#a1a1aa;--primary:#4779e9;--on-primary:#ffffff;
    --green:#4ade80;--green-bg:rgba(34,197,94,.16);--amber:#fbbf24;--amber-bg:rgba(245,158,11,.16);
    --red:#f87171;--red-bg:rgba(239,68,68,.16);--blue-bg:rgba(71,121,233,.18);--purple:#c084fc;--purple-bg:rgba(168,85,247,.16);
  }
}
*{box-sizing:border-box;-webkit-tap-highlight-color:transparent}
html,body{margin:0;padding:0;background:var(--bg);color:var(--ink);font:14px/1.5 -apple-system,BlinkMacSystemFont,"SF Pro Text","Inter",system-ui,sans-serif;min-height:100dvh}
button,input,textarea,select{font:inherit;color:inherit}
.app{max-width:860px;margin:0 auto;min-height:100dvh;display:flex;flex-direction:column}
.topbar{position:sticky;top:0;z-index:20;display:flex;align-items:center;justify-content:space-between;gap:10px;padding:12px 16px;background:color-mix(in srgb,var(--surface) 88%,transparent);backdrop-filter:blur(16px);border-bottom:1px solid var(--line)}
.brand{display:flex;align-items:center;gap:9px;font-weight:600;letter-spacing:-.01em}
.brand-dot{width:9px;height:9px;border-radius:99px;background:var(--green);box-shadow:0 0 0 3px var(--green-bg)}
.brand-dot.off{background:var(--muted);box-shadow:none}
.pill{display:inline-flex;align-items:center;gap:5px;padding:3px 9px;border-radius:999px;font-size:11.5px;font-weight:500;background:var(--soft);color:var(--text);border:1px solid var(--line)}
.pill.primary{background:var(--blue-bg);color:var(--primary);border-color:transparent}
.pill.green{background:var(--green-bg);color:var(--green);border-color:transparent}
.pill.amber{background:var(--amber-bg);color:var(--amber);border-color:transparent}
.pill.red{background:var(--red-bg);color:var(--red);border-color:transparent}
.pill.purple{background:var(--purple-bg);color:var(--purple);border-color:transparent}
.tabs{display:flex;gap:4px;padding:8px 16px;background:var(--surface);border-bottom:1px solid var(--line);overflow-x:auto}
.tab{border:0;background:transparent;padding:7px 13px;border-radius:8px;font-size:13px;font-weight:500;color:var(--muted);cursor:pointer;white-space:nowrap;transition:background .15s,color .15s}
.tab.active{background:var(--soft);color:var(--ink)}
main{flex:1;padding:16px;display:flex;flex-direction:column;gap:14px;padding-bottom:92px}
.card{background:var(--card);border:1px solid var(--line);border-radius:12px;padding:14px 16px;display:flex;flex-direction:column;gap:10px}
.card-title{font-weight:600;font-size:15px;display:flex;align-items:center;justify-content:space-between;gap:8px}
.muted{color:var(--muted);font-size:12.5px}
.row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.between{justify-content:space-between}
.field{display:flex;flex-direction:column;gap:5px}
.field label{font-size:12px;color:var(--muted);font-weight:500}
input[type=text],input[type=password],textarea,select{width:100%;background:var(--surface);border:1px solid var(--line-strong);border-radius:9px;padding:9px 11px;outline:none;transition:border-color .15s}
input:focus,textarea:focus,select:focus{border-color:var(--primary)}
textarea{resize:vertical;min-height:72px}
.btn{border:1px solid var(--line);background:var(--soft);color:var(--ink);border-radius:9px;padding:8px 13px;font-size:13px;font-weight:500;cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:6px;transition:opacity .12s,transform .08s}
.btn:active{transform:scale(.98)}
.btn.primary{background:var(--primary);border-color:transparent;color:var(--on-primary)}
.btn.green{background:var(--green-bg);border-color:transparent;color:var(--green)}
.btn.danger{background:var(--red-bg);border-color:transparent;color:var(--red)}
.btn.sm{padding:5px 10px;font-size:12px;border-radius:7px}
.btn:disabled{opacity:.45;cursor:not-allowed}
.msg{padding:11px 13px;border-radius:11px;border:1px solid var(--line);background:var(--card);white-space:pre-wrap;word-break:break-word;font-size:13.5px}
.msg.user{background:var(--soft);border-color:transparent;margin-left:20px}
.msg-head{font-size:11.5px;font-weight:600;color:var(--muted);margin-bottom:4px;display:flex;justify-content:space-between}
.composer{position:fixed;bottom:0;left:0;right:0;z-index:25;background:color-mix(in srgb,var(--surface) 92%,transparent);backdrop-filter:blur(16px);border-top:1px solid var(--line);padding:10px 14px calc(10px + env(safe-area-inset-bottom))}
.composer-inner{max-width:860px;margin:0 auto;display:flex;gap:8px;align-items:flex-end}
.composer-inner textarea{min-height:40px;max-height:130px;padding:9px 12px}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(260px,1fr));gap:10px}
.issue-card{background:var(--card);border:1px solid var(--line);border-radius:11px;padding:12px 14px;display:flex;flex-direction:column;gap:8px;cursor:pointer}
.issue-card:hover{border-color:var(--line-strong)}
.code-input{font-family:ui-monospace,SFMono-Regular,Menlo,monospace;font-size:22px;letter-spacing:.28em;text-align:center;font-weight:600}
.toast{position:fixed;top:64px;left:50%;transform:translateX(-50%);z-index:50;background:var(--ink);color:var(--bg);padding:8px 14px;border-radius:999px;font-size:12.5px;font-weight:500;box-shadow:0 8px 24px rgba(0,0,0,.22);display:none}
.perm-card{border-color:var(--amber);background:color-mix(in srgb,var(--amber-bg) 38%,var(--card))}
.hidden{display:none!important}
</style>
</head>
<body>
<div class="app">
  <header class="topbar">
    <div class="brand">
      <span id="connDot" class="brand-dot off"></span>
      <span id="hostTitle">Kwork Agent Space</span>
      <span id="modeBadge" class="pill hidden"></span>
    </div>
    <div class="row">
      <button id="btnRefresh" class="btn sm hidden" onclick="refreshAll()">刷新</button>
      <button id="btnUnpair" class="btn sm hidden" onclick="unpair()">断开</button>
    </div>
  </header>

  <nav id="navTabs" class="tabs hidden">
    <button class="tab active" data-tab="space" onclick="switchTab('space')">任务看板 Space</button>
    <button class="tab" data-tab="chat" onclick="switchTab('chat')">实时对话 Chat</button>
    <button class="tab" data-tab="pool" onclick="switchTab('pool')">智能体池 Pool</button>
  </nav>

  <main>
    <!-- Pairing Screen -->
    <section id="pairView" class="card" style="max-width:460px;margin:28px auto;width:100%">
      <div class="card-title">连接 Kwork 工作台</div>
      <div class="muted">输入主机「设置 → 远端协同」显示的 6 位一次性配对码，即可在手机或浏览器中双向派发任务、审批权限和评审交付。</div>
      <div class="field">
        <label>6 位配对码</label>
        <input id="pairCode" class="code-input" type="text" inputmode="numeric" maxlength="7" placeholder="000 000">
      </div>
      <div class="field">
        <label>本机名称</label>
        <input id="pairDevice" type="text" placeholder="iPhone / Remote Browser">
      </div>
      <div class="field">
        <label>接入权限</label>
        <select id="pairRole">
          <option value="controller">双向控制（派发任务 / 发消息 / 审批）</option>
          <option value="viewer">只读观察（仅查看进度与对话）</option>
        </select>
      </div>
      <button id="pairBtn" class="btn primary" onclick="doPair()">配对并连接</button>
      <div id="pairErr" class="muted" style="color:var(--red)"></div>
    </section>

    <!-- Space Board Tab -->
    <section id="tab-space" class="hidden" style="display:flex;flex-direction:column;gap:12px">
      <div class="card">
        <div class="card-title">
          <span>远程派活 · 新建任务</span>
          <span id="rolePill" class="pill primary"></span>
        </div>
        <div class="field">
          <input id="newTitle" type="text" placeholder="输入任务标题，例如：修复登录态刷新并补齐单测">
        </div>
        <div class="field">
          <textarea id="newDesc" placeholder="补充上下文、验收标准或约束（可选）"></textarea>
        </div>
        <div class="row">
          <select id="newAssignee" style="flex:1;min-width:150px"></select>
          <select id="newPriority" style="width:110px">
            <option value="medium">中优</option>
            <option value="high">高优</option>
            <option value="urgent">紧急</option>
            <option value="low">低优</option>
          </select>
          <label class="row muted" style="gap:4px;cursor:pointer">
            <input id="newWorktree" type="checkbox"> Worktree 隔离
          </label>
        </div>
        <div class="row between">
          <label class="row muted" style="gap:4px;cursor:pointer">
            <input id="newAutoDispatch" type="checkbox" checked> 创建后立即派发执行
          </label>
          <button class="btn primary sm" onclick="createRemoteIssue()">派发任务</button>
        </div>
      </div>

      <div class="row" id="colFilters"></div>
      <div id="issuesList" class="grid"></div>
    </section>

    <!-- Live Chat Tab -->
    <section id="tab-chat" class="hidden" style="display:flex;flex-direction:column;gap:12px">
      <div id="permBox" class="hidden"></div>
      <div id="chatMessages" style="display:flex;flex-direction:column;gap:10px"></div>
    </section>

    <!-- Agent Pool & Squads Tab -->
    <section id="tab-pool" class="hidden" style="display:flex;flex-direction:column;gap:12px">
      <div class="card">
        <div class="card-title">智能体池 · Agent Office</div>
        <div id="agentsGrid" class="grid"></div>
      </div>
      <div class="card">
        <div class="card-title">智能体小队 · Squads</div>
        <div id="squadsGrid" class="grid"></div>
      </div>
    </section>
  </main>

  <div id="chatComposer" class="composer hidden">
    <div class="composer-inner">
      <textarea id="promptInput" rows="1" placeholder="发送指令或运行中插话…"></textarea>
      <button class="btn sm" onclick="sendChatAction('steer')">插话</button>
      <button class="btn primary sm" onclick="sendChatAction('send')">发送</button>
      <button class="btn danger sm" onclick="sendChatAction('abort')">停止</button>
    </div>
  </div>
</div>
<div id="toast" class="toast"></div>

<script>
const LS_KEY = 'kwork_remote_auth_v1';
let auth = null;
let spaceData = null;
let chatData = null;
let currentTab = 'space';
let colFilter = 'all';
let pollTimer = null;

function toast(msg, warn){
  const el = document.getElementById('toast');
  el.textContent = msg;
  el.style.background = warn ? 'var(--red)' : 'var(--ink)';
  el.style.color = warn ? '#fff' : 'var(--bg)';
  el.style.display = 'block';
  clearTimeout(toast._t);
  toast._t = setTimeout(()=>{ el.style.display = 'none'; }, 2800);
}
function uuid(){
  if (crypto && crypto.randomUUID) return crypto.randomUUID();
  return 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, c => {
    const r = Math.random()*16|0; return (c==='x'?r:(r&3|8)).toString(16);
  });
}
function esc(s){
  return String(s||'').replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
}
async function api(path, opts={}){
  const headers = Object.assign({'content-type':'application/json'}, opts.headers||{});
  if (auth && auth.token) headers['authorization'] = 'Bearer ' + auth.token;
  const res = await fetch(path, Object.assign({}, opts, {headers}));
  const txt = await res.text();
  let data = {};
  try { data = txt ? JSON.parse(txt) : {}; } catch(_) {}
  if (!res.ok) throw new Error(data.error || ('HTTP ' + res.status));
  return data;
}
function init(){
  const params = new URLSearchParams(location.search);
  if (params.get('code')) document.getElementById('pairCode').value = params.get('code');
  const ua = /iPhone|iPad|Android/i.test(navigator.userAgent) ? 'Mobile Browser' : 'Remote Browser';
  document.getElementById('pairDevice').value = ua;
  try {
    const saved = localStorage.getItem(LS_KEY);
    if (saved) auth = JSON.parse(saved);
  } catch(_){}
  if (auth && auth.token) enterConnected();
}
async function doPair(){
  const code = document.getElementById('pairCode').value.replace(/\s+/g,'');
  const device_name = document.getElementById('pairDevice').value.trim() || 'Remote Browser';
  const requested_role = document.getElementById('pairRole').value;
  const err = document.getElementById('pairErr');
  err.textContent = '';
  if (code.length !== 6) { err.textContent = '请输入完整 6 位配对码'; return; }
  document.getElementById('pairBtn').disabled = true;
  try {
    const res = await api('/v1/pair', {
      method: 'POST',
      body: JSON.stringify({ code, device_name, requested_role })
    });
    auth = res;
    localStorage.setItem(LS_KEY, JSON.stringify(auth));
    toast('配对成功 · 已接入 ' + (res.host_name || 'Kwork'));
    enterConnected();
  } catch (e) {
    err.textContent = e.message;
  } finally {
    document.getElementById('pairBtn').disabled = false;
  }
}
function unpair(){
  localStorage.removeItem(LS_KEY);
  auth = null;
  clearInterval(pollTimer);
  document.getElementById('pairView').classList.remove('hidden');
  document.getElementById('navTabs').classList.add('hidden');
  document.getElementById('btnRefresh').classList.add('hidden');
  document.getElementById('btnUnpair').classList.add('hidden');
  document.getElementById('chatComposer').classList.add('hidden');
  document.getElementById('connDot').classList.add('off');
  ['space','chat','pool'].forEach(t => document.getElementById('tab-'+t).classList.add('hidden'));
}
function enterConnected(){
  document.getElementById('pairView').classList.add('hidden');
  document.getElementById('navTabs').classList.remove('hidden');
  document.getElementById('btnRefresh').classList.remove('hidden');
  document.getElementById('btnUnpair').classList.remove('hidden');
  document.getElementById('connDot').classList.remove('off');
  document.getElementById('hostTitle').textContent = (auth.host_name || 'Kwork') + ' · Agent Space';
  document.getElementById('rolePill').textContent = auth.role === 'controller' ? '双向控制' : '只读观察';
  switchTab(currentTab);
  refreshAll();
  clearInterval(pollTimer);
  pollTimer = setInterval(refreshAll, 3500);
}
function switchTab(tab){
  currentTab = tab;
  document.querySelectorAll('.tab').forEach(el => el.classList.toggle('active', el.dataset.tab === tab));
  ['space','chat','pool'].forEach(t => document.getElementById('tab-'+t).classList.toggle('hidden', t !== tab));
  document.getElementById('chatComposer').classList.toggle('hidden', tab !== 'chat' || !auth || auth.role !== 'controller');
}
async function refreshAll(){
  if (!auth) return;
  try {
    const [sp, ch] = await Promise.all([
      api('/v1/space'),
      api('/v1/chat/messages').catch(()=>null)
    ]);
    spaceData = sp;
    chatData = ch;
    renderSpace();
    renderChat();
    renderPool();
  } catch (e) {
    if (/401|403|未授权|撤销|过期/.test(e.message)) {
      toast('连接已失效，请重新配对', true);
      unpair();
    }
  }
}
const COL_LABELS = {all:'全部',in_review:'待评审',in_progress:'执行中',queued:'排队中',blocked:'阻塞',backlog:'待办',done:'已完成'};
function colPillClass(c){
  return {in_review:'amber',in_progress:'primary',queued:'purple',blocked:'red',done:'green',backlog:''}[c]||'';
}
function renderSpace(){
  if (!spaceData || !spaceData.space) return;
  const sp = spaceData.space;
  const mb = document.getElementById('modeBadge');
  mb.textContent = sp.mode === 'shared_team' ? '团队共享' : '个人空间';
  mb.classList.remove('hidden');

  const sel = document.getElementById('newAssignee');
  const prev = sel.value;
  let opts = '';
  (sp.agents||[]).forEach(a => {
    opts += `<option value="agent:${esc(a.id)}">智能体 · ${esc(a.display_name)} (${esc(a.status)})</option>`;
  });
  (sp.squads||[]).forEach(sq => {
    opts += `<option value="squad:${esc(sq.id)}">小队 · ${esc(sq.name)}</option>`;
  });
  if (!opts) opts = '<option value="agent:aster">智能体 · Aster</option>';
  sel.innerHTML = opts;
  if (prev) sel.value = prev;

  const filters = document.getElementById('colFilters');
  const counts = {all:(sp.issues||[]).length};
  (sp.issues||[]).forEach(i => { counts[i.column] = (counts[i.column]||0)+1; });
  filters.innerHTML = Object.keys(COL_LABELS).map(k =>
    `<button class="btn sm ${colFilter===k?'primary':''}" onclick="colFilter='${k}';renderSpace()">${COL_LABELS[k]} ${counts[k]||0}</button>`
  ).join('');

  const list = document.getElementById('issuesList');
  const visible = (sp.issues||[]).filter(i => colFilter==='all' || i.column===colFilter);
  if (!visible.length) {
    list.innerHTML = '<div class="card muted">当前筛选下暂无任务，可在上方直接新建并派发。</div>';
    return;
  }
  const canEdit = auth && auth.role === 'controller';
  list.innerHTML = visible.map(i => {
    const asg = formatAssignee(sp, i.assignee);
    const review = i.column === 'in_review' && canEdit ? `
      <div class="row" style="margin-top:4px">
        <button class="btn green sm" onclick="spaceAct({action:'approve_review',issue_id:'${i.id}'})">通过评审</button>
        <button class="btn sm" onclick="askChanges('${i.id}')">退回修改</button>
      </div>` : '';
    const dispatch = (i.column === 'backlog' || i.column === 'queued' || i.column === 'blocked') && canEdit ?
      `<button class="btn primary sm" onclick="spaceAct({action:'dispatch_issue',issue_id:'${i.id}'})">立即派发</button>` : '';
    return `<div class="issue-card">
      <div class="row between">
        <span class="muted" style="font-family:ui-monospace,monospace">${esc(i.key)}</span>
        <span class="pill ${colPillClass(i.column)}">${esc(COL_LABELS[i.column]||i.column)}</span>
      </div>
      <div style="font-weight:600">${esc(i.title)}</div>
      ${i.description ? `<div class="muted">${esc(i.description.slice(0,120))}</div>` : ''}
      ${i.last_output_summary ? `<div class="muted" style="border-left:2px solid var(--primary);padding-left:8px">${esc(i.last_output_summary.slice(0,140))}</div>` : ''}
      <div class="row between" style="margin-top:auto">
        <span class="pill">${esc(asg)}</span>
        <div class="row">${dispatch}</div>
      </div>
      ${review}
    </div>`;
  }).join('');
}
function formatAssignee(sp, a){
  if (!a || a.kind === 'unassigned') return '未指派';
  if (a.kind === 'agent') {
    const f = (sp.agents||[]).find(x => x.id === a.agent_id);
    return f ? f.display_name : a.agent_id;
  }
  if (a.kind === 'squad') {
    const f = (sp.squads||[]).find(x => x.id === a.squad_id);
    return f ? ('小队: ' + f.name) : 'Squad';
  }
  const m = (sp.members||[]).find(x => x.id === a.member_id);
  return m ? m.name : '成员';
}
async function createRemoteIssue(){
  const title = document.getElementById('newTitle').value.trim();
  if (!title) { toast('请输入任务标题', true); return; }
  const description = document.getElementById('newDesc').value.trim();
  const priority = document.getElementById('newPriority').value;
  const worktree_isolation = document.getElementById('newWorktree').checked;
  const auto_dispatch = document.getElementById('newAutoDispatch').checked;
  const rawAsg = document.getElementById('newAssignee').value;
  let assignee = { kind: 'unassigned' };
  if (rawAsg.startsWith('agent:')) assignee = { kind:'agent', agent_id: rawAsg.slice(6) };
  else if (rawAsg.startsWith('squad:')) assignee = { kind:'squad', squad_id: rawAsg.slice(6) };
  await spaceAct({
    action: 'create_issue',
    title, description, priority, assignee, worktree_isolation, auto_dispatch,
    source_channel: 'Mobile Remote'
  });
  document.getElementById('newTitle').value = '';
  document.getElementById('newDesc').value = '';
}
async function askChanges(id){
  const note = prompt('请输入需要 Agent 修改的评审意见：');
  if (!note || !note.trim()) return;
  await spaceAct({ action:'request_changes', issue_id: id, feedback: note.trim() });
}
async function spaceAct(payload){
  try {
    const r = await api('/v1/space/action', { method:'POST', body: JSON.stringify(payload) });
    toast(r.message || '已同步到 Kwork');
    await refreshAll();
  } catch(e) { toast(e.message, true); }
}
function renderChat(){
  const box = document.getElementById('chatMessages');
  const permBox = document.getElementById('permBox');
  if (!chatData) {
    box.innerHTML = '<div class="card muted">主机当前未打开共享对话。你仍然可以在「任务看板」中直接远程新建并派发任务。</div>';
    permBox.classList.add('hidden');
    return;
  }
  const perms = chatData.pending_permissions || [];
  if (perms.length && auth.role === 'controller') {
    permBox.classList.remove('hidden');
    permBox.innerHTML = perms.map(p => `<div class="card perm-card">
      <div class="card-title"><span>需要你的授权审批</span><span class="pill amber">${esc(p.method||'Permission')}</span></div>
      <div class="muted">${esc(p.summary||'智能体请求执行操作')}</div>
      <div class="row">
        <button class="btn green sm" onclick="decidePerm('${esc(p.id)}', true)">批准执行</button>
        <button class="btn danger sm" onclick="decidePerm('${esc(p.id)}', false)">拒绝</button>
      </div>
    </div>`).join('');
  } else {
    permBox.classList.add('hidden');
  }
  const msgs = chatData.messages || [];
  if (!msgs.length) {
    box.innerHTML = '<div class="card muted">暂无消息记录。在下方输入指令即可远程控制主机智能体。</div>';
    return;
  }
  box.innerHTML = msgs.map(m => `<div class="msg ${m.role==='user'?'user':''}">
    <div class="msg-head"><span>${m.role==='user'?'你':'智能体'}</span><span>${esc(m.status||'')}</span></div>
    <div>${esc(m.text)}</div>
  </div>`).join('');
}
async function sendChatAction(kind){
  const input = document.getElementById('promptInput');
  const text = input.value.trim();
  let action = null;
  if (kind === 'abort') action = { kind: 'abort_turn' };
  else {
    if (!text) return;
    action = kind === 'steer' ? { kind:'steer_or_queue', text } : { kind:'send_prompt', text };
  }
  try {
    const res = await api('/v1/command', {
      method: 'POST',
      body: JSON.stringify({ request_id: uuid(), action })
    });
    if (res.outcome && res.outcome.state === 'rejected') {
      toast(res.outcome.reason || '操作被拒绝', true);
    } else {
      if (kind !== 'abort') input.value = '';
      toast(kind === 'abort' ? '已发送停止信号' : '指令已送达主机');
      setTimeout(refreshAll, 500);
    }
  } catch(e) { toast(e.message, true); }
}
async function decidePerm(pending_id, allow){
  try {
    await api('/v1/command', {
      method: 'POST',
      body: JSON.stringify({ request_id: uuid(), action: { kind:'decide_permission', pending_id, allow } })
    });
    toast(allow ? '已批准授权' : '已拒绝授权');
    setTimeout(refreshAll, 400);
  } catch(e) { toast(e.message, true); }
}
function renderPool(){
  if (!spaceData || !spaceData.space) return;
  const sp = spaceData.space;
  document.getElementById('agentsGrid').innerHTML = (sp.agents||[]).map(a => `<div class="issue-card">
    <div class="row between">
      <strong>${esc(a.display_name)}</strong>
      <span class="pill ${a.status==='busy'?'primary':(a.status==='idle'?'green':'')}">${esc(a.status)}</span>
    </div>
    <div class="muted">并发 ${a.active_runs}/${a.max_concurrent} · 运行 ${a.total_runs} 次 · ${a.total_tokens} tok</div>
    <div class="row">
      <span class="pill">${esc(a.access_scope)}</span>
      ${(a.bound_skills||[]).map(s => `<span class="pill purple">${esc(s)}</span>`).join('')}
    </div>
  </div>`).join('') || '<div class="muted">暂无已探测的智能体</div>';
  document.getElementById('squadsGrid').innerHTML = (sp.squads||[]).map(sq => `<div class="issue-card">
    <strong>${esc(sq.name)}</strong>
    <div class="muted">${esc(sq.description)}</div>
    <div class="row">${(sq.stages||[]).map((st,idx) => `<span class="pill">${idx+1}. ${esc(st.name)}</span>`).join('')}</div>
  </div>`).join('') || '<div class="muted">暂无小队</div>';
}
init();
</script>
</body>
</html>
"##;
