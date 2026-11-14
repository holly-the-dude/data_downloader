const test = require('node:test');
const assert = require('node:assert/strict');
const {eligible, filtered, selectedBytes} = require('../ui/model.js');
const rows = [{id: 'co', title: 'Colorado', filename: 'colorado.pmtiles', size: 10}, {id: 'ut', title: 'Utah', filename: 'utah.pmtiles', size: 30}];
const state = {catalog: rows, storage: {ready: true, available: 20}, installed: [], busy: false};
test('selection respects drive capacity, existing files, and running batches', () => {
  assert.equal(eligible(rows[0], state), true);
  assert.equal(eligible(rows[1], state), false);
  assert.equal(eligible(rows[0], {...state, storage: {ready: false}}), false);
  assert.equal(eligible(rows[0], {...state, installed: ['co']}), false);
  assert.equal(eligible(rows[0], {...state, busy: true}), false);
});
test('filtering and batch capacity use file metadata', () => {
  assert.deepEqual(filtered(state, 'COLORADO', false), [rows[0]]);
  assert.deepEqual(filtered(state, '', true), [rows[0]]);
  assert.equal(selectedBytes(rows, new Set(['co', 'ut'])), 40);
});
test('ZIM language, collection, and latest edition filters preserve independent variants',()=>{
 const catalog=[{id:'old',source:'wiki',title:'Book',filename:'book_maxi_2025-01.zim',languages:['eng'],category:'books'},
 {id:'new',source:'wiki',title:'Book',filename:'book_maxi_2026-01.zim',languages:['eng'],category:'books'},
 {id:'mini',source:'wiki',title:'Book',filename:'book_mini_2025-01.zim',languages:['eng'],category:'books'},
 {id:'fr',source:'wiki',title:'Book',filename:'fr_2026-01.zim',languages:['fra'],category:'books'}];
 assert.deepEqual(filtered({...state,catalog},'',false,{source:'wiki',language:'eng',category:'books',latest:true}).map(r=>r.id),['new','mini']);
});
