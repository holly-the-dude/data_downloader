const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {JSDOM}=require('jsdom');
const ui=path.join(__dirname,'../ui');
test('real UI filters catalogs, retains unchanged catalogs, and gates destructive clone requests',async()=>{
 const dom=new JSDOM(fs.readFileSync(path.join(ui,'index.html'),'utf8'),{runScripts:'outside-only',url:'http://localhost/'});
 const w=dom.window,calls=[];
 const catalog=[{id:'map',source:'maps',title:'Colorado',filename:'co.pmtiles',size:10,destination:'maps/pmtiles/co.pmtiles'},
 {id:'en',source:'wiki',title:'English encyclopedia',filename:'wiki_en_2026-01.zim',size:20,languages:['eng'],category:'wikipedia',destination:'wiki/wiki_en_2026-01.zim'},
 {id:'fr',source:'wiki',title:'French encyclopedia',filename:'wiki_fr_2026-01.zim',size:20,languages:['fra'],category:'wikipedia',destination:'wiki/wiki_fr_2026-01.zim'}];
 const snapshot={catalog,storage:{ready:true,root:'/USB',available:100,total:200,free:100,reserve:1},jobs:[],installed:[],sources:{},warnings:[],routing:{downloads:[]},clone:{},catalog_revision:1};
 w.setTimeout=()=>0;
 w.__TAURI__={event:{listen:async()=>{}},core:{invoke:async(command,args)=>{
  calls.push({command,args});
  if(command==='snapshot'){const value=structuredClone(snapshot);if(args?.knownRevision===1)delete value.catalog;return value;}
  if(command==='discover_drives')return ['/USB'];
  if(command==='clone_scan')return {token:'one-use',devices:[{id:'/dev/source',label:'Source',size:100,serial:'A',mounted:[],blocked_reason:''},{id:'/dev/target',label:'Spare',size:200,serial:'B',mounted:[],blocked_reason:''}]};
  return null;
 }}};
 // Separate evals do not share lexical const bindings in JSDOM; load as one script.
 w.eval(fs.readFileSync(path.join(ui,'model.js'),'utf8')+'\n'+fs.readFileSync(path.join(ui,'app.js'),'utf8'));
 const settle=()=>new Promise(resolve=>setImmediate(resolve));await settle();await settle();
 assert.match(w.document.getElementById('files').textContent,/Colorado/);
 w.document.querySelector('[data-source="wiki"]').click();
 assert.match(w.document.getElementById('files').textContent,/English encyclopedia/);
 assert.doesNotMatch(w.document.getElementById('files').textContent,/French encyclopedia/);
 const language=w.document.getElementById('language');language.value='fra';language.dispatchEvent(new w.Event('input'));
 assert.match(w.document.getElementById('files').textContent,/French encyclopedia/);
 w.document.querySelector('[data-source="clone"]').click();w.document.getElementById('clone-scan').click();await settle();
 const source=w.document.getElementById('clone-source'),target=w.document.getElementById('clone-destination'),confirmation=w.document.getElementById('clone-confirmation');
 source.value='/dev/source';target.value='/dev/target';confirmation.value='wrong';confirmation.dispatchEvent(new w.Event('input'));
 assert.equal(w.document.getElementById('clone-start').disabled,true);
 confirmation.value='ERASE /dev/target';confirmation.dispatchEvent(new w.Event('input'));
 assert.equal(w.document.getElementById('clone-start').disabled,false);
 w.document.getElementById('clone-start').click();await settle();
 assert.equal(calls.find(c=>c.command==='clone_start').args.confirmation,'ERASE /dev/target');
 assert.ok(calls.some(c=>c.command==='snapshot'&&c.args?.knownRevision===1));
 dom.window.close();
});
