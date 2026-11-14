"use strict";
// Shared with Node tests; no browser or Tauri dependencies.
const LibraryModel = (() => {
  const active = new Set(["queued", "resolving", "downloading", "copying", "verifying", "extracting"]);
  function bytes(value) {
    if (!value) return "0 B";
    const exponent = Math.min(4, Math.floor(Math.log(value) / Math.log(1024)));
    return (value / 1024 ** exponent).toFixed(exponent ? 1 : 0) + " " + ["B", "KiB", "MiB", "GiB", "TiB"][exponent];
  }
  function eligible(row, state) {
    return state.storage.ready && state.internet?.status !== "offline" && !state.busy && !state.installed.includes(row.id) && row.size <= state.storage.available;
  }
  function filtered(state, query, fits, options = {}) {
    const text = query.trim().toLowerCase();
    let rows = state.catalog.filter(row => (row.source || "maps") === (options.source || "maps")
      && `${row.title} ${row.filename} ${row.description || ""} ${row.category || ""}`.toLowerCase().includes(text)
      && (!fits || (state.storage.ready && row.size > 0 && row.size <= state.storage.available))
      && (!options.language || row.languages?.includes(options.language))
      && (!options.category || row.category === options.category));
    if (options.latest) {
      const newest = new Map();
      for (const row of rows) { const match = row.filename.match(/^(.*)_(\d{4}-\d{2})\.zim$/); if (match && (!newest.has(match[1]) || newest.get(match[1]) < match[2])) newest.set(match[1], match[2]); }
      rows = rows.filter(row => { const match = row.filename.match(/^(.*)_(\d{4}-\d{2})\.zim$/); return !match || newest.get(match[1]) === match[2]; });
    }
    return rows;
  }
  function selectedBytes(rows, selection) { return rows.reduce((sum, row) => sum + (selection.has(row.id) ? row.size : 0), 0); }
  return {active, bytes, eligible, filtered, selectedBytes};
})();
if (typeof module !== "undefined") module.exports = LibraryModel;
