//! Minimal operations console: job status, failures, retry/cancel/regenerate, integration health.
//!
//! Deliberately tiny and dependency-free. Playback, library management and podcast/RSS features
//! live in the upstream applications (Audiobookshelf, BookOrbit), not here. The page contains no
//! data: it calls the authenticated API from the browser with a token the operator pastes in, which is
//! kept in `sessionStorage` only. All dynamic text is inserted with `textContent`.

use axum::extract::State;
use axum::http::{header, HeaderValue};
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::Router;

use crate::state::AppState;

const INDEX: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Voxloom</title><link rel="stylesheet" href="/ui.css"></head><body>
<header><h1>Voxloom</h1><!--AUTH_CONTROLS--><button id="sync">Sync library</button></header>
<main><section><h2>Integrations</h2><ul id="providers"></ul></section>
<section><h2>Jobs</h2><label>State <select id="filter"><option value="">all</option><option>queued</option><option>extracting</option><option>generating</option><option>validating</option><option>publishing</option><option>failed</option><option>completed</option><option>cancelled</option></select></label>
<table><thead><tr><th>Kind</th><th>Book</th><th>State</th><th>Attempt</th><th>Detail</th><th></th></tr></thead><tbody id="jobs"></tbody></table></section>
<p id="msg" role="status"></p></main><script src="/ui.js"></script></body></html>"#;

const JS: &str = r#"(()=>{
const $=id=>document.getElementById(id), msg=t=>{$('msg').textContent=t};
const tok=()=>sessionStorage.getItem('voxloom-token')||'';
async function api(path,opt={}){const headers={'Content-Type':'application/json'};if(tok())headers.Authorization='Bearer '+tok();const r=await fetch('/api/v1'+path,{...opt,headers});
 if(!r.ok){let m=r.status+'';try{m=(await r.json()).error.message}catch(e){}throw new Error(m)}return r.headers.get('content-type')?.includes('json')?r.json():r.text()}
function el(tag,text,cls){const e=document.createElement(tag);if(text!==undefined)e.textContent=text;if(cls)e.className=cls;return e}
async function act(id,verb,q=''){try{await api('/jobs/'+id+'/'+verb+q,{method:'POST'});msg(verb+' ok');load()}catch(e){msg(e.message)}}
async function load(){
 try{
  const ps=await api('/providers?check=true');const ul=$('providers');ul.replaceChildren();
  for(const p of ps){ul.append(el('li',p.name+' ('+p.kind+'): '+(p.healthy===null?'unchecked':p.healthy?'ok':'DOWN - '+p.detail),p.healthy===false?'bad':''))}
  const f=$('filter').value;const jobs=await api('/jobs?limit=100'+(f?'&state='+f:''));const tb=$('jobs');tb.replaceChildren();
  for(const j of jobs){const tr=el('tr');tr.append(el('td',j.kind),el('td',j.book_id.slice(0,8)),el('td',j.state,j.state),el('td',j.attempt+'/'+j.max_attempts),
   el('td',j.failure?j.failure.stage+': '+j.failure.message:(j.not_before?'retry after '+j.not_before:'')));
   const td=el('td');
   const b=(t,fn)=>{const x=el('button',t);x.onclick=fn;td.append(x)};
   if(j.state==='failed'){b('Retry',()=>act(j.id,'retry'));b('Force',()=>act(j.id,'retry','?force=true'))}
   if(!['completed','cancelled'].includes(j.state))b('Cancel',()=>act(j.id,'cancel'));
   if(j.notebook_url){const a=document.createElement('a');a.href=j.notebook_url;a.textContent='Notebook';a.target='_blank';a.rel='noopener';td.append(a)}
   b('Regenerate',()=>act(j.id,'regenerate'));tr.append(td);tb.append(tr)}
  msg('updated '+new Date().toLocaleTimeString())
 }catch(e){msg(e.message)}}
if($('save'))$('save').onclick=()=>{sessionStorage.setItem('voxloom-token',$('token').value);$('token').value='';load()};
$('sync').onclick=async()=>{try{const r=await api('/books/sync',{method:'POST'});msg('seen '+r.seen+', new '+r.new_books.length);load()}catch(e){msg(e.message)}};
$('filter').onchange=load;load();setInterval(load,10000)})();"#;

const CSS: &str = "body{font:14px system-ui,sans-serif;margin:0;color:#1b1b1f;background:#fafafa}header{display:flex;gap:.75rem;align-items:center;padding:.75rem 1rem;background:#24292f;color:#fff}header h1{font-size:1.1rem;margin:0 1rem 0 0}main{padding:1rem;max-width:70rem;margin:auto}table{width:100%;border-collapse:collapse}td,th{text-align:left;padding:.35rem .5rem;border-bottom:1px solid #ddd}button{margin-right:.25rem}.failed,.bad{color:#b00020}.completed{color:#1b7f3b}ul{padding-left:1.2rem}";

pub fn router() -> Router<AppState> {
    let csp = HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'");
    Router::new()
        .route(
            "/",
            get(move |State(state): State<AppState>| async move {
                let controls = if state.auth_token.is_some() {
                    r#"<label>API token <input id="token" type="password" autocomplete="off"></label><button id="save">Use token</button>"#
                } else {
                    ""
                };
                (
                    [(header::CONTENT_SECURITY_POLICY, csp)],
                    Html(INDEX.replace("<!--AUTH_CONTROLS-->", controls)),
                )
            }),
        )
        .route(
            "/ui.js",
            get(|| async { ([(header::CONTENT_TYPE, "text/javascript")], JS).into_response() }),
        )
        .route(
            "/ui.css",
            get(|| async { ([(header::CONTENT_TYPE, "text/css")], CSS).into_response() }),
        )
}
