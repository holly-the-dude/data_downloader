"use strict";
const $ = id => document.getElementById(id);
const {active, bytes, eligible, filtered, selectedBytes} = LibraryModel;
let state = {storage: {}, catalog: [], jobs: [], installed: [], warnings: [], sources: {}, routing: {}, clone: {}, busy: false, refreshing: false};
let source = "maps", page = 0, visible = [], selected = new Set(), refreshing = false, choosing = false;
let cloneOffer = null, filterRevision = -1;
const pageSize = 40;
const titles = {maps: "OpenStreetMap tiles", streetzim: "StreetZim maps", routing: "Routing", wiki: "ZIM Library", survivor: "Survivor Library", upload: "Add files", clone: "Clone drive"};
const folders = {music: "music", data: "library", ebooks: "calibre/put_new_books_here"};
const destinations = {maps:"maps/pmtiles",streetzim:"wiki",wiki:"wiki",routing:"maps/osm",survivor:"library"};
const hints = {
  maps:"Regional PMTiles. Exact length, Git LFS SHA-256, and PMTiles headers are checked.",
  wiki:"Kiwix offline websites, encyclopedias, books, and videos. Exact size and SHA-256 are obtained from Metalink metadata before downloading. Language and collection filters only affect this tab.",
  streetzim:"StreetZim regional maps from Internet Archive. Exact size, MD5, and ZIM headers are checked. Restart the Library after returning the USB.",
  routing:"US regional extracts from Geofabrik. Exact size, MD5, and OSM PBF headers are checked. Download a region, then choose it below for the next Library startup.",
  survivor:"Survivor Library category ZIPs. Only PDFs are extracted into a category folder. CRCs and archive paths are checked; this source does not publish an upstream checksum. Extraction requires extra free space."
};
function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}
function notice(message = "") { $("notice").textContent = message; $("notice").hidden = !message; }
async function invoke(command, args) {
  if (!window.__TAURI__) throw new Error("Open this interface through the Library USB Downloader app. Browser-only mode cannot access drives or downloads.");
  return window.__TAURI__.core.invoke(command, args);
}
function destination(folder) { return state.storage.root ? `${state.storage.root.replace(/[\\/]$/, "")}/${folder}` : "Select a Library USB drive first."; }
function renderStorage() {
  const disk = state.storage;
  $("drive-path").textContent = disk.root || "No drive selected";
  $("storage-text").textContent = disk.ready ? `${bytes(disk.free)} free of ${bytes(disk.total)}` : disk.error || "Select your Library USB drive below.";
  $("storage-meter").value = disk.ready && disk.total ? (disk.total - disk.free) / disk.total * 100 : 0;
  $("storage-detail").textContent = disk.ready ? `${bytes(disk.total - disk.free)} used · ${bytes(disk.reserve)} reserved` : "A writable Library USB folder is required.";
  $("choose-drive").disabled = choosing || state.busy;
  $("use-drive").disabled = choosing || state.busy || !$("drives").value;
  $("scan").disabled = choosing || state.busy;
  $("drives").disabled = choosing || state.busy;
}
function renderSelection() {
  const total = selectedBytes(state.catalog, selected);
  const unknown = state.catalog.some(row => selected.has(row.id) && !row.size);
  $("selected").textContent = selected.size ? `${selected.size} selected · ${bytes(total)}${unknown ? " + sizes checked before download" : ""}` : "No files selected";
  $("download").disabled = !state.storage.ready || state.busy || !selected.size || total > state.storage.available;
  if(state.internet?.status==="offline")$("download").disabled=true;
  const available = visible.filter(row => eligible(row, state));
  $("select-page").disabled = !available.length;
  $("select-page").checked = available.length > 0 && available.every(row => selected.has(row.id));
  $("select-page").indeterminate = available.some(row => selected.has(row.id)) && !$("select-page").checked;
}
function renderFiles() {
  const rows = filtered(state, $("search").value, $("fits").checked, {source, language:source==="wiki" ? $("language").value : "", category:source==="wiki" ? $("collection").value : "", latest:source==="wiki" && $("latest").checked});
  const pages = Math.max(1, Math.ceil(rows.length / pageSize));
  page = Math.max(0, Math.min(page, pages - 1));
  visible = rows.slice(page * pageSize, (page + 1) * pageSize);
  $("files").replaceChildren();
  for (const row of visible) {
    const tr = element("tr"), checkCell = element("td"), check = element("input");
    check.type = "checkbox"; check.checked = selected.has(row.id); check.disabled = !eligible(row, state);
    check.setAttribute("aria-label", `Select ${row.filename}`);
    check.addEventListener("change", () => { check.checked ? selected.add(row.id) : selected.delete(row.id); renderSelection(); });
    checkCell.append(check);
    const title = element("td"); title.append(element("strong", row.title), element("small", row.filename));
    if (row.description) title.append(element("p", row.description, "zim-description"));
    if (row.date || row.flavour || row.languages?.length) title.append(element("small", [row.languages?.join(", "),row.category,row.flavour,row.date].filter(Boolean).join(" · ")));
    const details=element("details",undefined,"file-details");details.append(element("summary","File details"),element("p",`Saves to ${destination(row.destination)}`));title.append(details);
    const job = [...state.jobs].reverse().find(job => job.root === state.storage.root && job.destination === row.destination);
    const status = job && active.has(job.status) ? job.status : state.installed.includes(row.id) ? "Already present" : job?.status || "Ready";
    tr.append(checkCell, title, element("td", row.size ? `${row.size_is_approximate ? "≈ " : ""}${bytes(row.size)}` : "Size checked on download"), element("td", status));
    $("files").append(tr);
  }
  if (!visible.length) {
    const cell = element("td", state.refreshing || refreshing ? "Checking download sources…" : state.catalog.length ? "No matching files. Check language and collection filters." : "Refresh sources to load the catalogs. Local imports and cloning work offline.", "empty");
    cell.colSpan = 4; const tr = element("tr"); tr.append(cell); $("files").append(tr);
  }
  $("page").textContent = `Page ${page + 1} of ${pages}`;
  $("previous").disabled = page === 0; $("next").disabled = page + 1 >= pages;
  $("count").textContent = `${rows.length} files`;
  renderSelection();
}
function renderJobs() {
  $("queue-count").textContent = `${state.jobs.filter(j => active.has(j.status)).length} active`;
  $("jobs").replaceChildren();
  if (!state.jobs.length) $("jobs").append(element("p", "No transfers queued yet."));
  for (const job of [...state.jobs].reverse()) {
    const block = element("article", undefined, "job"), head = element("div", undefined, "job-head");
    head.append(element("strong", job.filename));
    if (active.has(job.status)) {
      const cancel = element("button", job.cancelled ? "Cancelling…" : "Cancel", "secondary");
      cancel.disabled = job.cancelled;
      cancel.addEventListener("click", async () => { try { await invoke("cancel", {id: job.id}); await poll(); } catch (e) { notice(String(e)); } });
      head.append(cancel);
    } else if (job.item_id && job.status !== "complete") {
      const retry=element("button","Retry / resume","secondary");retry.disabled=state.busy || !state.storage.ready;
      retry.addEventListener("click",()=>action("retry",{id:job.id}));head.append(retry);
    }
    const progress = element("progress"); progress.max = job.total || 1; progress.value = job.bytes;
    progress.setAttribute("aria-label", `${job.filename} progress`);
    if (["resolving","verifying","extracting"].includes(job.status)) progress.removeAttribute("value");
    block.append(head, element("p", `${job.status} · ${bytes(job.bytes)} / ${bytes(job.total)}`), progress, element("small", `${job.root}/${job.destination}`));
    if (job.error) block.append(element("p", job.error, "warning"));
    if (job.sha256) block.append(element("small", `Saved content SHA-256: ${job.sha256}`));
    $("jobs").append(block);
  }
}
function render() {
  for (const id of selected) if (!state.catalog.some(row => row.id === id) || state.installed.includes(id)) selected.delete(id);
  renderStorage(); renderSources(); renderFilters(); renderFiles(); renderJobs(); renderRouting(); renderClone();
  $("internet-panel").hidden=state.internet?.status==="online";$("internet-message").textContent=state.internet?.message || "Checking this computer’s internet connection…";
  $("refresh").disabled = refreshing || state.refreshing;
  $("refresh").textContent = refreshing || state.refreshing ? "Checking sources…" : "Refresh sources";
  $("download-panel").hidden = ["upload","clone"].includes(source);
  $("upload-panel").hidden = source !== "upload";
  $("clone-panel").hidden = source !== "clone";
  $("zim-filters").hidden = source !== "wiki";
  $("source-hint").textContent = hints[source] || "";
  $("destination").textContent = destinations[source] ? `Saves to ${destination(destinations[source])}` : source === "upload" ? "Copy local content onto your Library USB." : "Whole external disk cloning requires administrator approval.";
  $("upload-destination").textContent = `Saves to ${destination(folders[document.querySelector('[name="category"]:checked').value])}`;
  $("import").disabled = !state.storage.ready || state.busy || choosing;
  $("import-folder").disabled = $("import").disabled;
  for (const button of document.querySelectorAll("[data-source]")) button.setAttribute("aria-pressed", String(button.dataset.source === source));
}
function renderSources() {
  $("sources").replaceChildren();
  for (const key of Object.keys(destinations)) {
    const info=state.sources[key] || {status:state.refreshing ? "checking" : "cached", count:state.catalog.filter(r=>r.source===key).length};
    const card=element("article",undefined,"source");card.append(element("h3",titles[key]),element("p",`${info.status} · ${info.count || 0} files`, info.error ? "warning" : ""));
    if(info.error) card.append(element("p",info.error,"warning"));$("sources").append(card);
  }
}
function renderFilters() {
  if(filterRevision===state.catalog_revision) return;filterRevision=state.catalog_revision;
  const language=$("language").value, category=$("collection").value;
  const codes=new Set(["eng"]), collections=new Set();
  for(const row of state.catalog.filter(r=>r.source==="wiki")){for(const code of row.languages||[])codes.add(code);if(row.category)collections.add(row.category);}
  $("language").replaceChildren(element("option","All languages"));$("language").firstChild.value="";
  const names=typeof Intl.DisplayNames==="function" ? new Intl.DisplayNames(["en"],{type:"language"}) : null;
  for(const code of [...codes].sort()){let name=code;try{name=names?.of(code)||code;}catch{}const option=element("option",`${name} (${code})`);option.value=code;$("language").append(option);}
  $("language").value=codes.has(language)?language:"";
  $("collection").replaceChildren(element("option","All collections"));$("collection").firstChild.value="";
  for(const value of [...collections].sort()){const option=element("option",value);option.value=value;$("collection").append(option);}$("collection").value=collections.has(category)?category:"";
}
function renderRouting(){
  $("routing-panel").hidden=source!=="routing" || !state.storage.ready;
  const info=state.routing||{};$("routing-status").textContent=info.error || `Active: ${info.active?.title || "No region selected"} · After next startup: ${info.pending?.title || "No change"}`;
  $("routing-downloads").replaceChildren();
  for(const row of info.downloads||[]){const block=element("div",undefined,"job-head");const use=element("button",info.pending?.filename===row.filename?"Selected":"Use after Library restart","secondary");use.disabled=state.busy||info.pending?.filename===row.filename;use.addEventListener("click",()=>action("select_routing",{filename:row.filename}));block.append(element("p",`${row.title} · ${bytes(row.size)}`),use);$("routing-downloads").append(block);}
  if(info.pending){const cancel=element("button","Cancel pending routing change","secondary");cancel.disabled=state.busy;cancel.addEventListener("click",()=>action("select_routing",{filename:null}));$("routing-downloads").append(cancel);}
}
function renderClone(){
  const info=state.clone||{},running=info.status==="running";
  $("clone-scan").disabled=state.busy||choosing;
  for(const id of ["clone-source","clone-destination","clone-confirmation"])$(id).disabled=state.busy;
  const from=cloneOffer?.devices.find(d=>d.id===$("clone-source").value),to=cloneOffer?.devices.find(d=>d.id===$("clone-destination").value);
  const valid=from && to && from.id!==to.id && !from.blocked_reason && !to.blocked_reason && !to.read_only && to.size>=from.size;
  const required=to?`ERASE ${to.id}`:"ERASE destination-ID";$("clone-confirm-label").textContent=required;
  $("clone-summary").textContent=from && to ? `${from.label} (${bytes(from.size)}) → ${to.label} (${bytes(to.size)}). ${valid ? "All destination data will be overwritten." : "Choose different eligible disks; the destination must be large enough."}` : "Scan, then identify both physical disks carefully.";
  $("clone-start").disabled=state.busy||!valid||$("clone-confirmation").value!==required;
  $("clone-cancel").hidden=!running;$("clone-progress").value=info.total?info.bytes/info.total*100:0;
  if(running && ["authorization","validation"].includes(info.phase))$("clone-progress").removeAttribute("value");
  $("clone-message").textContent=[info.status,info.phase,info.total?`${bytes(info.bytes)} / ${bytes(info.total)}`:"",info.message].filter(Boolean).join(" · ");
}
async function poll() { const fresh=await invoke("snapshot",{knownRevision:state.catalog_revision??null});state={...state,...fresh,catalog:fresh.catalog||state.catalog};render(); }
async function action(command,args){try{await invoke(command,args);notice();await poll();return true;}catch(e){notice(String(e));return false;}}
async function refresh() {
  if (refreshing) return;
  refreshing = true; notice(); render();
  try { await invoke("refresh_catalog"); await poll(); if (state.warnings.length) notice(state.warnings.join("; ")); }
  catch (e) { notice(`Could not refresh sources. Local imports and cloning still work. ${e}`); }
  finally { refreshing = false; await poll(); }
}
async function scan() {
  const paths = await invoke("discover_drives");
  $("drives").replaceChildren(element("option", paths.length ? "Choose a drive…" : "No Library drives detected"));
  $("drives").firstChild.value = "";
  for (const path of paths) { const option = element("option", path); option.value = path; $("drives").append(option); }
  // Show candidates but require selection before allowing writes to a drive.
  if (paths.length === 1) $("drives").value = paths[0];
  renderStorage();
}
async function choose(command, args) {
  choosing = true; render(); notice();
  try { await invoke(command, args); selected.clear(); await poll(); }
  catch (e) { notice(String(e)); }
  finally { choosing = false; render(); }
}
$("drives").addEventListener("change", renderStorage);
$("use-drive").addEventListener("click", () => choose("select_drive", {path: $("drives").value}));
$("choose-drive").addEventListener("click", () => choose("choose_drive"));
$("scan").addEventListener("click", () => scan().catch(e => notice(String(e))));
$("refresh").addEventListener("click", () => refresh().catch(e => notice(String(e))));
$("download").addEventListener("click", async () => { try { await invoke("download", {ids: [...selected]}); selected.clear(); notice(); await poll(); } catch (e) { notice(String(e)); } });
$("import").addEventListener("click", () => choose("import_files", {category: document.querySelector('[name="category"]:checked').value}));
$("import-folder").addEventListener("click", () => choose("import_folder", {category: document.querySelector('[name="category"]:checked').value}));
$("clone-scan").addEventListener("click",async()=>{try{cloneOffer=await invoke("clone_scan");for(const id of ["clone-source","clone-destination"]){$(id).replaceChildren(element("option","Choose a disk…"));$(id).firstChild.value="";for(const disk of cloneOffer.devices){const option=element("option",`${disk.id} · ${disk.label} · ${bytes(disk.size)} · ${disk.serial || disk.mounted.join(", ") || "unmounted"}${disk.blocked_reason ? ` · ${disk.blocked_reason}` : ""}`);option.value=disk.id;option.disabled=Boolean(disk.blocked_reason)||(id==="clone-destination"&&disk.read_only);$(id).append(option);}}$("clone-confirmation").value="";notice();renderClone();}catch(e){notice(String(e));}});
for(const id of ["clone-source","clone-destination","clone-confirmation"])$(id).addEventListener("input",renderClone);
$("clone-start").addEventListener("click",async()=>{if(await action("clone_start",{token:cloneOffer.token,source:$("clone-source").value,destination:$("clone-destination").value,confirmation:$("clone-confirmation").value})){cloneOffer=null;$("clone-confirmation").value="";renderClone();}});
$("clone-cancel").addEventListener("click",()=>action("clone_cancel"));
for (const button of document.querySelectorAll("[data-source]")) button.addEventListener("click", () => { source = button.dataset.source; render(); });
for (const input of document.querySelectorAll('[name="category"]')) input.addEventListener("change", render);
for (const id of ["search", "fits","language","collection","latest"]) $(id).addEventListener("input", () => { page = 0; renderFiles(); });
$("previous").addEventListener("click", () => { page--; renderFiles(); });
$("next").addEventListener("click", () => { page++; renderFiles(); });
$("select-page").addEventListener("change", () => { for (const row of visible.filter(row => eligible(row, state))) $("select-page").checked ? selected.add(row.id) : selected.delete(row.id); renderFiles(); });
async function start() {
  render();
  if (!window.__TAURI__) { notice("Desktop app required: launch with npm run dev. This HTML preview does not access files or download content."); return; }
  await window.__TAURI__.event.listen("close-blocked", () => notice("Transfers are still running. Finish or cancel the queue before closing, then safely eject the USB."));
  await poll();
  await scan();
  // Poll completion before scheduling the next request to avoid overlapping disk scans.
  async function tick() { try { await poll(); } catch (e) { notice(String(e)); } finally { setTimeout(tick, 1000); } }
  setTimeout(tick, 1000);
  await refresh();
}
start().catch(e => notice(String(e)));
