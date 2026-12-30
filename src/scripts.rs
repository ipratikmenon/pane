//! Scripts the browser runs in pages: reader view, hiding parts of a page, and logins.

use serde_json::json;

/// Tells the browser when the user sends a login form. Only real clicks and keys count, so
/// neither a page nor an agent can set it off.
pub const WATCH_LOGINS: &str = r#"(()=>{if(top!==window||typeof chrome==='undefined'||!chrome.webview)return;const post=chrome.webview.postMessage.bind(chrome.webview);let last='';
const text=/^(text|email|tel|)$/;
const look=()=>{const p=[...document.querySelectorAll('input[type=password]')].filter(e=>e.value&&e.checkVisibility());if(p.length!==1)return;
const all=[...(p[0].form||document).querySelectorAll('input')],u=all.slice(0,all.indexOf(p[0])).filter(e=>text.test(e.type)&&e.value).pop();
const k=(u?u.value:'')+'\n'+p[0].value;if(k===last)return;last=k;post({pane:'login',user:u?u.value:'',password:p[0].value})};
addEventListener('click',e=>{if(e.isTrusted&&e.composedPath().some(n=>n.matches&&n.matches('button,input[type=submit],[role=button]')))look()},true);
addEventListener('keydown',e=>{if(e.isTrusted&&e.key==='Enter'&&e.target.tagName==='INPUT')look()},true)})()"#;

/// Fills in a login the user chose, if the page is still the one it belongs to.
pub fn fill_login(origin: &str, user: &str, password: &str) -> String {
    format!("(()=>{{if(location.origin!=={})return false;const U={},P={};{}}})()", json!(origin), json!(user), json!(password), r#"
const p=[...document.querySelectorAll('input[type=password]')].find(e=>e.checkVisibility());
const all=[...((p&&p.form)||document).querySelectorAll('input')].filter(e=>e.checkVisibility());
const texts=(p?all.slice(0,all.indexOf(p)):all).filter(e=>/^(text|email|tel|)$/.test(e.type));
const u=p?texts.pop():texts.find(e=>/user|email|login/i.test(e.name+e.id+e.autocomplete));
const put=(e,v)=>{Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(e,v);for(const t of['input','change'])e.dispatchEvent(new Event(t,{bubbles:true}))};
if(u&&U)put(u,U);if(p){put(p,P);p.focus()}return!!(p||u)"#)
}

/// Shows only the article, or goes back to the page. Answers whether it found one.
pub const READER: &str = r#"(()=>{if(window.__paneReader){window.__paneReader();return true}
const score=new Map,add=(e,n)=>e&&e!==document.documentElement&&score.set(e,(score.get(e)||0)+n);
for(const p of document.querySelectorAll('p,pre,blockquote')){const n=p.innerText?p.innerText.trim().length:0;if(n<50||!p.checkVisibility())continue;add(p.parentElement,n);add(p.parentElement.parentElement,n/2)}
let best=null,top=250;for(const[e,n]of score)if(n>top){top=n;best=e}
if(!best)return false;
const c=best.cloneNode(true),a=[...best.querySelectorAll('*')],b=[...c.querySelectorAll('*')];
b.forEach((e,i)=>{if(!a[i].checkVisibility()&&getComputedStyle(a[i]).display!=='contents')e.dataset.gone=1;if(e.tagName==='IMG')e.src=a[i].currentSrc||a[i].dataset.src||a[i].src});
c.querySelectorAll('[data-gone],script,style,link,iframe,form,button,input,select,textarea,nav,aside,footer,object,embed,h1,[role=navigation]').forEach(e=>e.remove());
for(const e of c.querySelectorAll('*'))for(const t of[...e.attributes])if(!/^(href|src|alt|colspan|rowspan|datetime|viewBox|d)$/.test(t.name))e.removeAttribute(t.name);
const host=document.createElement('div');host.style.cssText='all:initial!important;position:fixed!important;inset:0!important;z-index:2147483647!important';
const root=host.attachShadow({mode:'closed'}),s=new CSSStyleSheet;
s.replaceSync(`main{position:absolute;inset:0;overflow:auto;background:#faf9f5;color:#1f1e1d;font:19px/1.65 Georgia,serif}article{max-width:680px;margin:0 auto;padding:56px 24px 120px}h1{font-size:34px;line-height:1.2;margin:0 0 8px}.at{font:14px "Segoe UI",sans-serif;opacity:.6;margin:0 0 32px}h2,h3,h4{line-height:1.3;margin:1.6em 0 .5em}img,video,svg{max-width:100%;height:auto}a{color:#a4492c}pre,code{font:15px/1.5 Consolas,monospace}pre{overflow:auto;padding:14px;background:#8881;border-radius:8px}blockquote{margin:1em 0;padding-left:18px;border-left:3px solid #8886}table{border-collapse:collapse;font-size:16px;display:block;overflow:auto}td,th{border:1px solid #8885;padding:5px 9px}@media(prefers-color-scheme:dark){main{background:#191919;color:#dcdad5}a{color:#e39a80}}`);
root.adoptedStyleSheets=[s];const m=document.createElement('main'),r=document.createElement('article'),h=document.createElement('h1'),w=document.createElement('p');
const t=document.querySelector('h1');h.textContent=(t&&t.innerText.trim())||document.title;w.className='at';w.textContent=location.hostname.replace(/^www\./,'');
r.append(h,w,c);m.append(r);root.append(m);m.tabIndex=-1;
const was=document.documentElement.style.overflow;document.documentElement.style.overflow='hidden';document.documentElement.append(host);m.focus();
window.__paneReader=()=>{host.remove();document.documentElement.style.overflow=was;delete window.__paneReader};return true})()"#;

/// Shows a QR code of the address over the page. Made here: nothing is sent anywhere.
pub fn qr(url: &str) -> Option<String> {
    let q = qrcodegen::QrCode::encode_text(url, qrcodegen::QrCodeEcc::Medium).ok()?;
    let (n, mut d) = (q.size(), String::new());
    for y in 0..n {
        for x in (0..n).filter(|x| q.get_module(*x, y)) {
            d.push_str(&format!("M{x} {y}h1v1h-1z"));
        }
    }
    Some(format!("(()=>{{const N={n},D={},U={};{QR}}})()", json!(d), json!(url)))
}

const QR: &str = r#"const h=document.createElement('div');h.style.cssText='all:initial!important;position:fixed!important;inset:0!important;z-index:2147483647!important';
const r=h.attachShadow({mode:'closed'}),s=new CSSStyleSheet;s.replaceSync('.b{position:absolute;inset:0;display:grid;place-items:center;background:#0007}.c{background:#fff;color:#1f1e1d;padding:24px 24px 18px;border-radius:14px;width:260px;font:13px "Segoe UI",sans-serif;text-align:center;box-shadow:0 12px 48px #0006}svg{width:260px;height:260px;display:block;margin-bottom:12px}p{margin:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}');r.adoptedStyleSheets=[s];
const mk=(p,t,c)=>{const e=document.createElement(t);if(c)e.className=c;p.append(e);return e};const b=mk(r,'div','b'),c=mk(b,'div','c'),v=document.createElementNS('http://www.w3.org/2000/svg','svg'),p=document.createElementNS('http://www.w3.org/2000/svg','path');
v.setAttribute('viewBox',`0 0 ${N} ${N}`);v.setAttribute('shape-rendering','crispEdges');p.setAttribute('d',D);v.append(p);c.append(v);mk(c,'p').textContent=U;
const off=()=>{h.remove();removeEventListener('keydown',k,true)},k=e=>{if(e.key==='Escape')off()};b.onclick=off;addEventListener('keydown',k,true);document.documentElement.append(h)"#;

/// Selects the next place `text` stands, or the next one of the last search, for an engine that has
/// no search of its own.
pub fn find(text: Option<&str>) -> String {
    format!("(()=>{{const T={};{FIND}}})()", json!(text))
}

const FIND: &str = r#"let f=window.__paneFind;if(T!==null){f=window.__paneFind={at:-1,all:[]};const t=T.toLowerCase(),w=document.createTreeWalker(document.body,4);
if(t)for(let n;n=w.nextNode();){const e=n.parentElement;if(!e||/^(SCRIPT|STYLE|NOSCRIPT|TEXTAREA)$/.test(e.tagName))continue;const s=n.data.toLowerCase();let i=s.indexOf(t);if(i<0||!e.checkVisibility())continue;
for(;i>=0&&f.all.length<999;i=s.indexOf(t,i+t.length))f.all.push([n,i,t.length])}}
if(!f||!f.all.length){getSelection().removeAllRanges();return 0}f.at=(f.at+1)%f.all.length;const[n,i,k]=f.all[f.at],r=document.createRange();
try{r.setStart(n,i);r.setEnd(n,i+k)}catch{return 0}const s=getSelection();s.removeAllRanges();s.addRange(r);n.parentElement.scrollIntoView({block:'center'});return f.all.length"#;

/// Names a part of the page so that it can be found again: `path(e)` gives a selector.
pub const PATH: &str = r#"
const one=s=>{try{return document.querySelectorAll(s).length===1}catch{return false}};
const path=e=>{const v=[];for(;e&&e!==document.body;e=e.parentElement){if(e.id&&!/\d{3}/.test(e.id)&&one('#'+CSS.escape(e.id))){v.unshift('#'+CSS.escape(e.id));break}
const k=e.tagName.toLowerCase()+[...e.classList].filter(c=>!/\d{3}/.test(c)).slice(0,3).map(c=>'.'+CSS.escape(c)).join('');if(!v.length&&k.includes('.')&&one(k))return k;
v.unshift(e.tagName.toLowerCase()+':nth-of-type('+([...e.parentElement.children].filter(c=>c.tagName===e.tagName).indexOf(e)+1)+')')}
return(v[0]&&v[0][0]==='#'?'':'body > ')+v.join(' > ')};
"#;

/// Lets the user point at a part of the page and hide it. Runs again to stop.
pub fn pick() -> String {
    format!("(()=>{{if(window.__panePick){{window.__panePick();return}}{PATH}{PICK}}})()")
}

const PICK: &str = r#"const box=document.createElement('div');box.style.cssText='all:initial;position:fixed;z-index:2147483647;pointer-events:none;background:#d9775740;outline:2px solid #d97757;border-radius:3px';
document.documentElement.append(box);let at=null;
const move=e=>{at=document.elementFromPoint(e.clientX,e.clientY);if(!at||at===document.body||at===document.documentElement){at=null;box.style.display='none';return}const r=at.getBoundingClientRect();box.style.display='block';box.style.left=r.x+'px';box.style.top=r.y+'px';box.style.width=r.width+'px';box.style.height=r.height+'px'};
const stop=()=>{for(const[t,f]of on)removeEventListener(t,f,true);box.remove();delete window.__panePick};
const eat=e=>{e.preventDefault();e.stopImmediatePropagation()};
const take=e=>{eat(e);if(!at)return;const s=path(at);at.style.setProperty('display','none','important');stop();chrome.webview.postMessage({pane:'hide',selector:s})};
const esc=e=>{if(e.key==='Escape'){eat(e);stop();chrome.webview.postMessage({pane:'hide'})}};
const on=[['mousemove',move],['pointerdown',eat],['mousedown',eat],['mouseup',eat],['click',take],['keydown',esc]];
for(const[t,f]of on)addEventListener(t,f,true);window.__panePick=stop"#;
