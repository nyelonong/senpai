const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const {pairLines, rangeFor, wordRanges, moveSelection, guideParts, screenshotScenarios, markdownView} = require('../assets/review-diff.js');

const {qrCode} = require('../assets/qr.js');
const {pageRoute, forYou, jumpHits, shortName} = require('../assets/rail.js');

const line = (type, old_line, new_line, text = type) => ({type, old_line, new_line, text});

test('context and unequal replacement blocks retain source row coordinates', () => {
  const lines = [line('meta', null, null), line('context', 1, 1),
    line('remove', 2, null), line('remove', 3, null), line('add', null, 2),
    line('context', 4, 3)];
  assert.deepEqual(pairLines(lines), [
    {meta: 0}, {old: 1, new: 1}, {old: 2, new: 4},
    {old: 3, new: null}, {old: 5, new: 5},
  ]);
});

test('metadata separates hunks and no-newline markers', () => {
  const lines = [line('remove', 1, null), line('meta', null, null),
    line('add', null, 1), line('meta', null, null), line('context', 100, 100)];
  assert.deepEqual(pairLines(lines), [
    {old: 0, new: null}, {meta: 1}, {old: null, new: 2}, {meta: 3}, {old: 4, new: 4},
  ]);
});

test('every existing source line appears exactly once on its own side', () => {
  for (let removed = 0; removed < 5; removed++) {
    for (let added = 0; added < 5; added++) {
      const lines = [line('context', 1, 1),
        ...Array.from({length: removed}, (_, i) => line('remove', i + 2, null)),
        ...Array.from({length: added}, (_, i) => line('add', null, i + 2)),
        line('context', removed + 2, added + 2)];
      const original = JSON.stringify(lines);
      const pairs = pairLines(lines);
      for (const side of ['old', 'new']) {
        const shown = pairs.filter(row => row[side] != null).map(row => lines[row[side]][side + '_line']);
        assert.deepEqual(shown, lines.map(row => row[side + '_line']).filter(number => number != null));
      }
      assert.equal(JSON.stringify(lines), original);
    }
  }
  assert.deepEqual(pairLines([]), []);
});

test('selection ranges retain old/new coordinates and tolerate opposite-side gaps', () => {
  const lines = [line('context', 8, 8), line('remove', 9, null),
    line('add', null, 9), line('add', null, 10), line('context', 10, 11)];
  assert.deepEqual(rangeFor(lines, 'old', 0, 4), {start_line: 8, end_line: 10});
  assert.deepEqual(rangeFor(lines, 'new', 4, 0), {start_line: 8, end_line: 11});
  assert.equal(rangeFor(lines, 'old', 2, 3), null);
});

test('missing sides and discontinuous or invalid ranges cannot become annotations', () => {
  const lines = [line('context', 1, 1), line('meta', null, null), line('context', 100, 100)];
  assert.equal(rangeFor(lines, 'old', 0, 2), null);
  assert.equal(rangeFor(lines, 'new', 1, 1), null);
  assert.equal(rangeFor(lines, 'other', 0, 0), null);
  assert.equal(rangeFor(lines, 'new', -1, 2), null);
  assert.equal(rangeFor(lines, 'new', 0, 99), null);
});

const changedText = (text, ranges) => ranges.map(([start, end]) => text.slice(start, end));

test('word changes emphasize only differing words and values', () => {
  const before = 'const count = 1;';
  const after = 'const total = 2;';
  const ranges = wordRanges(before, after);
  assert.deepEqual(changedText(before, ranges.old), ['count', '1']);
  assert.deepEqual(changedText(after, ranges.new), ['total', '2']);
  assert.deepEqual(wordRanges(after, after), {old: [], new: []});
});

test('word ranges retain repeated words, punctuation, spaces and Unicode offsets', () => {
  for (const [before, after, old, added] of [
    ['foo(foo);', 'foo(bar);', ['foo'], ['bar']],
    ['a+b', 'a-b', ['+'], ['-']],
    ['a  b', 'a b', ['  '], [' ']],
    ['const 名 = "😀";', 'const 名 = "😎";', ['😀'], ['😎']],
    ['<img src=x>', '<img src=y>', ['x'], ['y']],
    ['', 'new', [], ['new']],
    ['old', '', ['old'], []],
  ]) {
    const ranges = wordRanges(before, after);
    assert.deepEqual(changedText(before, ranges.old), old);
    assert.deepEqual(changedText(after, ranges.new), added);
    for (const [text, spans] of [[before, ranges.old], [after, ranges.new]]) {
      assert.ok(spans.every(([start, end], i) => start >= 0 && end <= text.length && end > start && (!i || start > spans[i - 1][1])));
    }
  }
});

test('oversized word comparisons fall back without truncated text or partial ranges', () => {
  assert.equal(wordRanges('x '.repeat(400), 'y '.repeat(400)), null);
  assert.deepEqual(wordRanges('', ''), {old: [], new: []});
});

test('keyboard navigation moves and extends existing same-side source lines', () => {
  const lines = [line('meta', null, null), line('context', 8, 8), line('remove', 9, null),
    line('add', null, 9), line('context', 10, 10), line('meta', null, null), line('context', 100, 100)];
  const first = moveSelection(lines, null, 'ArrowDown');
  assert.deepEqual(first, {side: 'new', from: 1, to: 1});
  const next = moveSelection(lines, first, 'ArrowDown', true);
  assert.deepEqual(next, {side: 'new', from: 1, to: 3});
  assert.deepEqual(rangeFor(lines, next.side, next.from, next.to), {start_line: 8, end_line: 9});
  assert.deepEqual(moveSelection(lines, next, 'ArrowUp', true), first);
  assert.deepEqual(moveSelection(lines, first, 'ArrowLeft'), {side: 'old', from: 1, to: 1});
  assert.equal(moveSelection(lines, {side: 'old', from: 4, to: 4}, 'ArrowDown', true), null);
  assert.deepEqual(moveSelection(lines, {side: 'old', from: 4, to: 4}, 'ArrowDown'), {side: 'old', from: 6, to: 6});
});

test('keyboard side changes follow visual pairs and cannot select blank sides', () => {
  const lines = [line('remove', 1, null), line('remove', 2, null), line('add', null, 1)];
  const old = {side: 'old', from: 0, to: 0};
  const added = moveSelection(lines, old, 'ArrowRight');
  assert.deepEqual(added, {side: 'new', from: 2, to: 2});
  assert.deepEqual(moveSelection(lines, added, 'ArrowLeft'), old);
  assert.equal(moveSelection(lines, {side: 'old', from: 1, to: 1}, 'ArrowRight'), null);
  assert.deepEqual(moveSelection(lines, null, 'ArrowDown'), old);
  assert.equal(moveSelection(lines, old, 'ArrowUp'), null);
  assert.equal(moveSelection([], null, 'ArrowDown'), null);
  assert.equal(moveSelection([line('meta', null, null)], null, 'ArrowDown'), null);
  assert.equal(moveSelection(lines, old, 'Enter'), null);
  assert.equal(moveSelection(lines, {side: 'old', from: 0.5, to: 0.5}, 'ArrowDown'), null);
});

test('guide steps split hunks by line and leave no row unshown', () => {
  const hunk = text => ({type: 'meta', old_line: null, new_line: null, text});
  const lines = [hunk('@@ -1 +1 @@'), line('remove', 1, null), line('add', null, 1),
    hunk('@@ -16,6 +28,18 @@'), line('context', 16, 28), line('add', null, 29), line('add', null, 30),
    line('context', 17, 31), line('remove', 18, null), line('add', null, 32), line('context', 19, 33),
    line('meta', null, null, '\\ No newline'),
    hunk('@@ -90 +90 @@'), line('remove', 90, null), line('add', null, 90)];
  assert.deepEqual(guideParts(lines, [[29, 30], [32, 40], [1, 1]]),
    {parts: [[3, 4, 5, 6], [7, 8, 9, 10, 11], [0, 1, 2]], rest: [12, 13, 14]});
  const deleted = [hunk('@@ -1,2 +0,0 @@'), line('remove', 1, null), line('remove', 2, null)];
  assert.deepEqual(guideParts(deleted, [[2, 2]]), {parts: [[2]], rest: [0, 1]});
  assert.deepEqual(guideParts([], [[1, 2]]), {parts: [[]], rest: []});
  const zeroContext = [hunk('@@ -7,2 +6,0 @@'), line('remove', 7, null), line('remove', 8, null), line('meta', null, null, '\\ No newline')];
  assert.deepEqual(guideParts(zeroContext, [[6, 6]]), {parts: [[0, 1, 2, 3]], rest: []});
  const trailing = [hunk('@@ -3,2 +3 @@'), line('context', 3, 3), line('remove', 4, null)];
  assert.deepEqual(guideParts(trailing, [[3, 3]]), {parts: [[0, 1, 2]], rest: []});
  const preamble = [hunk('diff --git a/x b/x'), hunk('@@ -5 +5 @@'), line('remove', 5, null), line('add', null, 5)];
  assert.deepEqual(guideParts(preamble, [[5, 5]]), {parts: [[0, 1, 2, 3]], rest: []});
});

const pageSource = fs.readFileSync(path.join(__dirname, '../assets/review-page.html'), 'utf8');
function pageFunction(name) {
  const start = pageSource.indexOf('function ' + name + '(');
  assert.ok(start >= 0, name);
  let depth = 0;
  for (let i = pageSource.indexOf('{', start); i < pageSource.length; i++) {
    depth += pageSource[i] === '{' ? 1 : pageSource[i] === '}' ? -1 : 0;
    if (!depth) return pageSource.slice(start, i + 1);
  }
  throw new Error('Unclosed page function: ' + name);
}

class TextNode {
  constructor(text) { this.nodeType = 3; this.data = text; }
  get textContent() { return this.data; }
  replaceWith(...nodes) {
    const parent = this.parent;
    parent.children.splice(parent.children.indexOf(this), 1, ...nodes);
    nodes.forEach(node => { node.parent = parent; });
  }
}

class Element {
  constructor(tag = 'div') {
    this.nodeType = 1;
    this.tagName = tag.toUpperCase();
    this.children = [];
    this.dataset = {};
    this.attributes = {};
    this.style = {setProperty() {}};
    this.listeners = {};
    this.hidden = false;
    if (tag === 'textarea') this.value = '';
    this.scrollTop = 0;
    this.classes = new Set();
    this.classList = {
      contains: name => this.classes.has(name),
      add: name => this.classes.add(name), remove: name => this.classes.delete(name),
      toggle: (name, on) => on ? this.classes.add(name) : this.classes.delete(name),
    };
  }
  set className(value) { this.classes = new Set(value.split(' ')); }
  get className() { return [...this.classes].join(' '); }
  set textContent(value) { this.children = []; if (value) this.appendChild(new TextNode(value)); }
  get textContent() { return this.children.map(child => child.textContent).join(''); }
  get childNodes() { return this.children; }
  get firstElementChild() { return this.children.find(child => child.nodeType === 1) || null; }
  append(...children) { children.forEach(child => this.appendChild(typeof child === 'string' ? new TextNode(child) : child)); }
  appendChild(child) { child.parent = this; this.children.push(child); }
  replaceChildren(...children) { this.children = []; this.append(...children); }
  prepend(node) { node.remove(); node.parent = this; this.children.unshift(node); }
  get nextElementSibling() { return this.parent.children.slice(this.parent.children.indexOf(this) + 1).find(child => child.nodeType === 1) || null; }
  after(node) { node.remove?.(); const siblings = this.parent.children; siblings.splice(siblings.indexOf(this) + 1, 0, node); node.parent = this.parent; }
  replaceWith(node) { this.after(node); this.remove(); }
  get isConnected() { return Boolean(this.parent); }
  get parentElement() { return this.parent; }
  remove() { if (this.parent) this.parent.children.splice(this.parent.children.indexOf(this), 1); this.parent = null; }
  setAttribute(name, value) { this.attributes[name] = value; }
  removeAttribute(name) { delete this.attributes[name]; }
  addEventListener(name, listener) { this.listeners[name] = listener; }
  getBoundingClientRect() { return this.bounds || {top: 0, bottom: 200}; }
  scrollIntoView() { this.scrolled = true; if (this.onScroll) this.onScroll(); }
  focus() { this.focused = true; }
  matches(selector) {
    const no = /:not\(([^)]*)\)/.exec(selector);
    if (no) return !this.matches(no[1]) && this.matches(selector.replace(no[0], ''));
    const tag = /^[a-z][a-z0-9-]*/i.exec(selector);
    if (tag && this.tagName !== tag[0].toUpperCase()) return false;
    const className = /^\.([\w-]+)/.exec(selector);
    if (className && !this.classes.has(className[1])) return false;
    return [...selector.matchAll(/\[data-([\w-]+)(?:="([^"]*)")?\]/g)]
      .every(([, key, value]) => key in this.dataset && (value === undefined || this.dataset[key] === value));
  }
  closest(selector) { return this.matches(selector) ? this : this.parent?.closest(selector); }
  querySelectorAll(selector) {
    return this.children.filter(child => child.nodeType === 1)
      .flatMap(child => [...(child.matches(selector) ? [child] : []), ...child.querySelectorAll(selector)]);
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
}

const readingFunctions = () => [pageOf('send.js').match(/async function readFrom\([\s\S]*?\n\}/)[0], pageSource.match(/^const readReview = .*$/m)[0]].join('\n');

function page(lines, file = {}) {
  const ui = Object.fromEntries(['diff', 'files', 'current-file', 'current-file-path', 'current-file-position',
    'view-inline', 'view-split', 'wrap-lines', 'file-filter', 'composer', 'composer-text', 'composer-where', 'message',
    'previous-change', 'next-change', 'change-position', 'tab-diff', 'tab-guided'].map(id => [id, new Element()]));
  ui.composer.hidden = true;
  const state = {files: [{repository: '/repo', path: 'src/example.js', status: 'modified', added: 1, removed: 1, lines, ...file}],
    threads: [], expanded: new Set([0]), diffView: 'split', reviewView: 'diff', reviewedChapters: new Set(), wrapLines: true, selection: null, painted: [], dragging: false, filter: '', markdownSource: new Set()};
  ['composer-save', 'composer-ask', 'review-comment', 'unsaved', 'q-head', 'q-list'].forEach(id => { ui[id] = new Element(); });
  ui['review-comment'].value = ui['composer-text'].value = '';
  const context = {PHONE: false, draft: {turn: 1, problem: ''}, matchMedia: () => ({matches: false}), clearTimeout, state, boot: {mode: 'diff', maxLines: 1500}, ReviewDiff: {pairLines, rangeFor, wordRanges, moveSelection, guideParts, markdownView},
    md: {render: text => '<p>' + text + '</p>'}, blockBody: block => block.source || '', escapeHtml: text => text,
    el: id => ui[id], document: {body: new Element('body'), createElement: tag => new Element(tag), createTextNode: text => new TextNode(text), querySelector: selector => ui.diff.querySelector(selector)},
    lineTokens: () => null, fileIcon: () => new Element(), statusClass: () => '',
    getComputedStyle: node => ({scrollMarginTop: node.dataset.row === undefined ? '0px' : '44px'}),
    hideComposer() {}, setCommentsCollapsed() {}, renderFiles() {},
    visibleFiles: () => state.files.filter(file => file.path.includes(state.filter))};
  const functions = ['isRepeatedHeader', 'sideNumber', 'pathLabel', 'makeRow', 'makeSideCell', 'diffRow', 'setDiffView', 'renderDiff', 'renderFileDiff',
    'setReviewView', 'onReviewTabKey', 'renderGuideOverview', 'renderGuidedDiff', 'guideLayout', 'visibleFiles',
    'markThreadedRows', 'lineAnchor', 'jumpToLine', 'threadCard', 'lineNumberFor', 'paintSelection', 'onRowPress', 'extendDiffSelection', 'selectionTarget',
    'jumpToThread', 'trackFile', 'markCodeChanges', 'readingPosition', 'restoreReadingPosition', 'setWrapLines',
    'onDiffKey', 'onSelectionEnter', 'showComposer', 'say', 'countOf', 'collectChangeStops', 'changeElement', 'trackChanges', 'stepChange',
    'renderedMarkdown', 'markdownToggle', 'markdownItems', 'renderMarkdownDiff', 'showFile', 'isClosed'];
  vm.createContext(context);
  vm.runInContext([...functions.map(pageFunction), 'async ' + pageFunction('sendChange'), readingFunctions(), pageOf('review-guide.js'), pageOf('review-questions.js')].join('\n'), context);
  context.renderDiff();
  return {context, state, ui};
}

test('clicks, shift selection and drags create side-specific annotations', () => {
  const {context, state} = page([line('context', 8, 8), line('remove', 9, null), line('add', null, 9)]);
  const old = context.diffRow(0, 0, 'old');
  old.listeners.mousedown({target: old.children[2], button: 0});
  assert.equal(context.selectionTarget().side, 'old');
  const removed = context.diffRow(0, 1, 'old');
  context.extendDiffSelection({target: removed.children[2], buttons: 1});
  assert.equal(context.selectionTarget().end_line, 9);
  const added = context.diffRow(0, 2, 'new');
  context.extendDiffSelection({target: added.children[2], buttons: 1});
  assert.equal(context.selectionTarget().side, 'old');
  added.listeners.mousedown({target: added.children[2], button: 0, shiftKey: true});
  assert.equal(context.selectionTarget().side, 'new');
  assert.equal(context.selectionTarget().start_line, 9);
  assert.equal(state.painted.length, 1);
  assert.equal(state.painted[0].dataset.side, 'new');
});

test('word emphasis crosses syntax spans safely without changing rendered code', () => {
  const source = '<img src=x>😀';
  const code = new Element('span');
  const syntax = new Element('span');
  syntax.className = 'hljs-string';
  syntax.textContent = 'img src=x';
  code.append(new TextNode('<'), syntax, new TextNode('>😀'));
  const context = {document: {createElement: tag => new Element(tag), createTextNode: text => new TextNode(text)}};
  vm.createContext(context);
  vm.runInContext(pageFunction('markCodeChanges'), context);
  context.markCodeChanges(code, [[1, 10], [11, 13]]);
  assert.equal(code.textContent, source);
  assert.equal(code.querySelectorAll('.word-change').map(mark => mark.textContent).join(''), 'img src=x😀');
  assert.equal(code.querySelector('.hljs-string'), syntax);
  assert.ok(code.querySelectorAll('.word-change').every(mark => mark.tagName === 'MARK'));
});

test('both rendered layouts emphasize changed words while retaining code and coordinates', () => {
  const before = 'const count = 1;';
  const after = 'const total = 2;';
  const {context, state, ui} = page([line('remove', 4, null, before), line('add', null, 4, after)]);
  for (const layout of ['split', 'inline']) {
    context.setDiffView(layout);
    assert.equal(context.diffRow(0, 0, 'old').querySelector('.code').textContent, before);
    assert.equal(context.diffRow(0, 1, 'new').querySelector('.code').textContent, after);
    assert.deepEqual(ui.diff.querySelectorAll('.word-change').map(mark => mark.textContent), ['count', '1', 'total', '2']);
    state.selection = {fileIndex: 0, side: 'old', from: 0, to: 0};
    assert.equal(context.selectionTarget().start_line, 4);
  }
});

test('wrapping preference and annotations survive reading-control changes', () => {
  const {context, state, ui} = page([line('context', 1, 1)]);
  state.pendingTarget = {side: 'new', start_line: 1};
  ui['composer-text'].value = 'Draft';
  context.setWrapLines(false);
  assert.ok(ui.diff.querySelector('.file').classes.has('nowrap'));
  context.setDiffView('inline');
  assert.equal(state.wrapLines, false);
  assert.ok(ui.diff.querySelector('.file').classes.has('nowrap'));
  context.setWrapLines(true);
  assert.equal(state.pendingTarget.start_line, 1);
  assert.equal(ui['composer-text'].value, 'Draft');
  context.boot.mode = 'document';
  context.setWrapLines(false);
  assert.equal(state.wrapLines, true);
});

test('real frontend keyboard handling targets source lines and guards other controls', () => {
  const {context, state, ui} = page([line('context', 1, 1), line('remove', 2, null), line('add', null, 2)]);
  let prevented = 0;
  const key = (key, extra = {}) => ({key, target: ui.diff, preventDefault() { prevented++; }, ...extra});
  context.onDiffKey(key('ArrowDown'));
  context.onDiffKey(key('ArrowLeft'));
  context.onDiffKey(key('ArrowDown', {shiftKey: true}));
  assert.equal(context.selectionTarget().side, 'old');
  assert.equal(context.selectionTarget().end_line, 2);
  assert.match(ui.message.textContent, /Before.*1.*2/);
  assert.ok(context.diffRow(0, 1, 'old').scrolled);
  const selection = JSON.stringify(state.selection);
  for (const extra of [{target: new Element('input')}, {ctrlKey: true}, {altKey: true}, {metaKey: true}]) {
    context.onDiffKey(key('ArrowDown', extra));
    assert.equal(JSON.stringify(state.selection), selection);
  }
  for (const guard of ['submitted', 'dialog']) {
    state[guard] = true;
    context.onDiffKey(key('ArrowUp'));
    assert.equal(JSON.stringify(state.selection), selection);
    state[guard] = false;
  }
  ui.composer.hidden = false;
  context.onDiffKey(key('ArrowUp'));
  assert.equal(JSON.stringify(state.selection), selection);
  ui.composer.hidden = true;
  context.boot.mode = 'document';
  context.onDiffKey(key('ArrowDown'));
  assert.equal(JSON.stringify(state.selection), selection);
  assert.equal(prevented, 3);
});

test('Enter comments only in the focused diff pane and preserves parked drafts', () => {
  const {context, state, ui} = page([line('context', 7, 7)]);
  state.selection = {fileIndex: 0, side: 'new', from: 0, to: 0};
  let prevented = 0;
  const enter = extra => ({key: 'Enter', target: ui.diff, preventDefault() { prevented++; }, ...extra});
  for (const extra of [{target: new Element('button')}, {target: new Element('input')},
    {target: new Element('textarea')}, {ctrlKey: true}, {metaKey: true}, {altKey: true}]) {
    assert.equal(context.onSelectionEnter(enter(extra)), false);
  }
  for (const guard of ['submitted', 'dialog']) {
    state[guard] = true;
    assert.equal(context.onSelectionEnter(enter()), false);
    state[guard] = false;
  }
  ui.composer.hidden = false;
  ui['composer-text'].value = 'Keep draft';
  assert.equal(context.onSelectionEnter(enter()), false);
  assert.equal(ui['composer-text'].value, 'Keep draft');
  ui.composer.hidden = true;
  assert.equal(context.onSelectionEnter(enter()), true);
  assert.equal(state.pendingTarget.start_line, 7);
  assert.equal(ui.composer.hidden, false);
  assert.equal(ui['composer-text'].focused, true);
  assert.equal(prevented, 1);
});

test('Enter on a document table preserves the open comment draft', () => {
  const {context, state, ui} = page([]);
  context.boot.mode = 'document';
  state.data = {path: '/plan.md'};
  state.selection = {mode: 'document', from: 7, to: 9};
  context.showComposer();
  ui['composer-text'].value = 'Check this assumption';
  const tableScroll = new Element();
  tableScroll.className = 'doc-table-scroll';
  context.onSelectionEnter({key: 'Enter', target: tableScroll, preventDefault() {}});
  assert.equal(ui['composer-text'].value, 'Check this assumption');
  assert.equal(ui['composer-where'].textContent, '/plan.md:7-9');
  assert.equal(ui.composer.hidden, false);
});

test('keyboard selection recovers an existing line after scrolling below the final source row', () => {
  const {context, ui} = page([line('context', 1, 1), line('context', 2, 2)]);
  for (const row of ui.diff.querySelectorAll('.row[data-row]')) row.getBoundingClientRect = () => ({top: -30, bottom: -10});
  context.onDiffKey({key: 'ArrowUp', target: ui.diff, preventDefault() {}});
  assert.equal(context.selectionTarget().start_line, 2);
});

test('view changes preserve saved annotations and unsent comment targets', () => {
  const {context, state, ui} = page([line('context', 1, 1), line('remove', 2, null), line('add', null, 2)]);
  const target = {scope: 'line', repository: '/repo', path: 'src/example.js', side: 'old', start_line: 2, end_line: 2};
  state.threads.push({text: 'Check the old line', target});
  state.pendingTarget = target;
  ui['composer-text'].value = 'Unsent draft';
  const original = JSON.stringify(state.threads);
  context.setDiffView('inline');
  context.setDiffView('split');
  assert.equal(JSON.stringify(state.threads), original);
  assert.equal(state.pendingTarget, target);
  assert.equal(ui['composer-text'].value, 'Unsent draft');
  assert.ok(context.diffRow(0, 1, 'old').classes.has('threaded'));
  assert.ok(!context.diffRow(0, 2, 'new').classes.has('threaded'));
  state.filter = 'hidden-file';
  context.jumpToThread(state.threads[0]);
  assert.equal(state.filter, '');
  assert.equal(context.diffRow(0, 1, 'old').scrolled, true);
});

test('empty cells cannot be selected and unlimited rendering works in both modes', () => {
  const lines = Array.from({length: 1502}, (_, i) => line('add', null, i + 1));
  const {context, ui} = page(lines);
  assert.equal(ui.diff.querySelectorAll('.row[data-row]').length, 1500);
  assert.equal(ui.diff.querySelector('.blank').listeners.mousedown, undefined);
  context.boot.maxLines = 0;
  context.renderDiff();
  assert.equal(ui.diff.querySelectorAll('.row[data-row]').length, lines.length);
  context.setDiffView('inline');
  assert.equal(ui.diff.querySelectorAll('.row[data-row]').length, lines.length);
});

function changePage(layout) {
  const hunk = text => ({type: 'meta', old_line: null, new_line: null, text});
  const fixture = page([hunk('@@ -1 +1 @@'), line('remove', 1, null), line('add', null, 1),
    hunk('@@ -40 +40 @@'), line('remove', 40, null), line('add', null, 40)]);
  const {context, state, ui} = fixture;
  state.files.push({...state.files[0], path: 'src/second.js', lines: [hunk('@@ -4 +4 @@'), line('add', null, 4)]});
  state.expanded.add(1);
  state.diffView = layout;
  context.renderDiff();
  ui.diff.children.forEach((block, file) => { block.bounds = {top: file * 500, bottom: (file + 1) * 500}; });
  for (const row of ui.diff.querySelectorAll('.row[data-row]')) {
    const top = Number(row.dataset.file) * 500 + Number(row.dataset.row) * 50;
    row.bounds = {top, bottom: top + 30};
  }
  context.trackFile();
  return fixture;
}

test('change navigation follows hunks across files in both layouts without wrapping', () => {
  for (const layout of ['inline', 'split']) {
    const {context, state, ui} = changePage(layout);
    assert.equal(ui['change-position'].textContent, 'Change 1 of 3');
    assert.equal(ui['previous-change'].disabled, true);
    context.stepChange(-1);
    assert.equal(ui.diff.querySelector('[data-file="0"][data-row="0"]').scrolled, undefined);
    context.stepChange(1);
    const second = ui.diff.querySelector('[data-file="0"][data-row="3"]');
    assert.equal(second.scrolled, true);
    second.bounds = {top: 44, bottom: 74};
    ui.diff.scrollTop = 106;
    context.trackFile();
    assert.equal(ui['change-position'].textContent, 'Change 2 of 3');
    context.stepChange(1);
    assert.equal(ui.diff.querySelector('[data-file="1"][data-row="0"]').scrolled, true);
    ui.diff.children[0].bounds = {top: -500, bottom: 0};
    ui.diff.children[1].bounds = {top: 0, bottom: 500};
    ui.diff.scrollTop = 500;
    context.trackFile();
    assert.equal(ui['next-change'].disabled, true);
    context.stepChange(1);
    assert.equal(state.currentChange, 2);
    context.stepChange(-1);
    assert.equal(second.scrolled, true);
  }
});

test('change navigation respects filtering and includes files without text hunks', () => {
  const {context, state, ui} = changePage('split');
  state.files.push({...state.files[0], path: 'image.png', binary: true, lines: []});
  state.filter = 'image.png';
  state.expanded.clear();
  context.renderDiff();
  assert.equal(ui['change-position'].textContent, 'Change 1 of 1');
  assert.equal(ui['previous-change'].disabled, true);
  assert.equal(ui['next-change'].disabled, true);
  state.filter = 'missing';
  context.renderDiff();
  assert.equal(ui['change-position'].textContent, '0 changes');
  assert.equal(ui['next-change'].disabled, true);
  context.stepChange(1);
  assert.equal(state.expanded.size, 0);
});

test('change navigation reveals collapsed and truncated hunks without changing drafts or annotations', () => {
  for (const layout of ['inline', 'split']) {
    const {context, state, ui} = changePage(layout);
    state.expanded.clear();
    context.renderDiff();
    context.stepChange(1);
    assert.equal(state.expanded.has(0), true);
    assert.equal(ui.diff.querySelector('[data-file="0"][data-row="0"]').scrolled, true);
    context.boot.maxLines = 3;
    context.renderDiff();
    const target = {scope: 'line', repository: '/repo', path: 'src/example.js', side: 'old', start_line: 1, end_line: 1};
    state.pendingTarget = target;
    state.threads.push({text: 'Keep this comment', target});
    ui['composer-text'].value = 'Keep this draft';
    ui.composer.hidden = false;
    context.stepChange(1);
    assert.equal(ui.diff.querySelector('[data-file="0"][data-row="3"]').scrolled, true);
    assert.equal(state.pendingTarget, target);
    assert.equal(ui['composer-text'].value, 'Keep this draft');
    assert.equal(state.threads[0].text, 'Keep this comment');
  }
});

test('change navigation stays inactive for document reviews and submitted decisions', () => {
  const {context, state, ui} = changePage('inline');
  context.boot.mode = 'document';
  context.stepChange(1);
  const second = ui.diff.querySelector('[data-file="0"][data-row="3"]');
  assert.equal(second.scrolled, undefined);
  context.boot.mode = 'diff';
  state.submitted = true;
  context.stepChange(1);
  assert.equal(second.scrolled, undefined);
});

test('clamped jumps advance the destination until manual scrolling resumes viewport tracking', () => {
  for (const layout of ['inline', 'split']) {
    const {context, state, ui} = changePage(layout);
    state.files.pop();
    context.renderDiff();
    const first = ui.diff.querySelector('[data-file="0"][data-row="0"]');
    const second = ui.diff.querySelector('[data-file="0"][data-row="3"]');
    first.bounds = {top: 0, bottom: 30};
    second.bounds = {top: 300, bottom: 330};
    second.onScroll = () => {
      ui.diff.scrollTop = 180;
      first.bounds = {top: -180, bottom: -150};
      second.bounds = {top: 120, bottom: 150};
    };
    context.trackFile();
    context.stepChange(1);
    assert.equal(ui['change-position'].textContent, 'Change 2 of 2');
    context.trackFile();
    assert.equal(ui['next-change'].disabled, true);
    context.stepChange(1);
    assert.equal(state.currentChange, 1);
    ui.diff.scrollTop = 0;
    first.bounds = {top: 0, bottom: 30};
    second.bounds = {top: 300, bottom: 330};
    context.trackFile();
    assert.equal(ui['change-position'].textContent, 'Change 1 of 2');
    assert.equal(ui['next-change'].disabled, false);
  }
});

function guidedPage(layout = 'split') {
  const fixture = changePage(layout);
  const {state} = fixture;
  state.data = {guide: {authored: true, summary: 'Share external content', before: 'No sharing', after: 'Sharing enabled',
    flow: {before: ['Content'], after: ['Content', 'Inbox', 'Thread']}, chapters: [
      {title: 'Receive content', summary: 'Receive intents first', file_indices: [1]},
      {title: 'Send content', summary: 'Upload and send', file_indices: [0]},
    ]}};
  return fixture;
}

test('Guided reorders one shared diff tree and preserves coordinates, comments, drafts and expansion', () => {
  for (const layout of ['inline', 'split']) {
    const {context, state, ui} = guidedPage(layout);
    const target = {scope: 'line', repository: '/repo', path: 'src/example.js', side: 'old', start_line: 40, end_line: 40};
    state.threads.push({text: 'Check this', target});
    state.pendingTarget = target;
    state.selection = {fileIndex: 0, side: 'old', from: 4, to: 4};
    ui['composer-text'].value = 'Unsent draft';
    const expanded = [...state.expanded];
    ui.diff.scrollTop = 120;
    context.setReviewView('guided');
    assert.equal(ui.diff.scrollTop, 0, 'first Guided visit starts at the overview');
    assert.deepEqual(ui.diff.querySelectorAll('.file').map(block => block.dataset.file), ['1', '0']);
    assert.deepEqual(Array.from(context.collectChangeStops(), stop => stop.fileIndex), [1, 0, 0]);
    assert.equal(context.selectionTarget().start_line, 40);
    assert.equal(context.diffRow(0, 4, 'old').classes.has('threaded'), true);
    assert.equal(ui.diff.attributes['aria-labelledby'], 'tab-guided');
    context.setDiffView(layout === 'split' ? 'inline' : 'split');
    context.jumpToThread(state.threads[0]);
    assert.equal(context.diffRow(0, 4, 'old').scrolled, true);
    context.setReviewView('diff');
    assert.deepEqual(ui.diff.querySelectorAll('.file').map(block => block.dataset.file), ['0', '1']);
    assert.equal(ui.diff.querySelectorAll('.guide-overview').length, 0);
    assert.equal(state.pendingTarget, target);
    assert.equal(ui['composer-text'].value, 'Unsent draft');
    assert.equal(state.threads[0].target, target);
    assert.deepEqual([...state.expanded], expanded);
    assert.equal(ui['tab-diff'].attributes['aria-selected'], 'true');
  }
});

test('Guided filtering, collapsed files and truncation retain navigation and complete source access', () => {
  const {context, state, ui} = guidedPage();
  state.files.push({...state.files[0], repository: '/other', path: 'src/example.js', binary: true, lines: []});
  state.expanded.add(2);
  state.data.guide.chapters.push({title: 'Other changes', summary: 'Review these too', file_indices: [2]});
  context.setReviewView('guided');
  assert.deepEqual(ui.diff.querySelectorAll('.file').map(block => block.dataset.file), ['1', '0', '2']);
  assert.equal(ui.diff.querySelectorAll('.row.meta').some(row => row.textContent.includes('Binary file')), true);
  state.filter = 'example';
  state.expanded.clear();
  context.boot.maxLines = 3;
  context.renderDiff();
  assert.deepEqual(Array.from(context.collectChangeStops(), stop => stop.fileIndex), [0, 0, 2]);
  context.stepChange(1);
  assert.equal(state.expanded.has(0), true);
  context.stepChange(1);
  assert.equal(context.diffRow(0, 5, 'new').dataset.row, '5');
  const target = {scope: 'line', repository: '/repo', path: 'src/second.js', side: 'new', start_line: 4, end_line: 4};
  context.jumpToThread({target});
  assert.equal(state.filter, '');
  assert.equal(context.diffRow(1, 1, 'new').scrolled, true);
  state.filter = 'missing';
  context.renderDiff();
  assert.equal(ui.diff.querySelectorAll('.file').length, 0);
  assert.equal(ui['change-position'].textContent, '0 changes');
});

test('guide text is literal, fallback is honest, and progress changes no comments or decision state', () => {
  const {context, state, ui} = guidedPage();
  const hostile = '<img src=x onerror=alert(1)>';
  state.data.guide.summary = hostile;
  state.data.guide.chapters[0].summary = hostile;
  context.setReviewView('guided');
  assert.ok(ui.diff.textContent.includes(hostile));
  assert.equal(ui.diff.querySelectorAll('.guide-overview')[0].querySelectorAll('img').length, 0);
  const progress = ui.diff.querySelector('.guide-progress').children[0];
  const threads = JSON.stringify(state.threads);
  progress.checked = true;
  progress.listeners.change();
  assert.equal(state.reviewedChapters.has(0), true);
  assert.equal(state.submitted, undefined);
  assert.equal(JSON.stringify(state.threads), threads);
  context.setReviewView('diff');
  context.setReviewView('guided');
  assert.equal(ui.diff.querySelector('.guide-progress').children[0].checked, true);
  state.data.guide.authored = false;
  state.data.guide.summary = 'No agent-authored guide was supplied.';
  context.renderDiff();
  assert.equal(ui.diff.querySelectorAll('.guide-comparison').length, 0);
  assert.ok(ui.diff.textContent.includes('Directory grouping'));
});

test('Guided steps show only their hunks, in step order, with leftovers kept and navigation following them', () => {
  for (const layout of ['inline', 'split']) {
    const {context, state, ui} = guidedPage(layout);
    state.data.guide.chapters[1].steps = [{title: 'Tail', note: 'Second hunk', file_index: 0, lines: [40, 40]}];
    state.data.guide.chapters[0].steps = [{title: 'Nowhere', note: 'Range with no hunk', file_index: 1, lines: [100, 120]}];
    context.setReviewView('guided');
    const steps = ui.diff.querySelectorAll('.guide-step');
    assert.deepEqual(steps.map(step => step.dataset.target), ['0:0', '0:rest', '1:0', '1:rest']);
    assert.ok(steps[0].textContent.includes('No changed lines fall in this range.'));
    const rowsOf = step => step.querySelectorAll('.row[data-row]').map(row => row.dataset.row);
    assert.deepEqual([...new Set(rowsOf(steps[2]))], ['3', '4', '5']);
    assert.deepEqual([...new Set(rowsOf(steps[3]))], ['0', '1', '2']);
    assert.deepEqual(Array.from(context.collectChangeStops(), stop => [stop.fileIndex, stop.row]), [[1, 0], [0, 3], [0, 0]]);
    assert.equal(context.diffRow(0, 4, 'old').dataset.row, '4');
  }
});

test('Guided selection paints and moves only within the drawn step block', () => {
  const {context, state, ui} = guidedPage('inline');
  state.data.guide.chapters[1].steps = [{title: 'Tail', note: 'Second hunk', file_index: 0, lines: [40, 40]}];
  context.setReviewView('guided');
  const other = context.diffRow(0, 2, 'new');
  other.listeners.mousedown({target: other.children[3], button: 0});
  assert.deepEqual(Array.from(state.painted, row => row.dataset.row), ['2']);
  ui.diff.focused = true;
  const key = name => context.onDiffKey({key: name, target: ui.diff, preventDefault() {}});
  key('ArrowDown');
  assert.deepEqual(state.selection && [state.selection.from, state.selection.to], [2, 2], 'row 3 is drawn in another step');
  const tail = context.diffRow(0, 5, 'new');
  tail.listeners.mousedown({target: tail.children[3], button: 0});
  key('ArrowUp');
  assert.deepEqual([state.selection.from, state.selection.to], [5, 5], 'the previous after-side row is drawn in another step');
});

test('review tabs support keyboard focus and cannot alter document or submitted reviews', () => {
  const {context, state, ui} = guidedPage();
  let prevented = 0;
  context.onReviewTabKey({key: 'ArrowRight', preventDefault() { prevented++; }});
  assert.equal(state.reviewView, 'guided');
  assert.equal(ui['tab-guided'].focused, true);
  assert.equal(ui['tab-guided'].tabIndex, 0);
  assert.equal(ui['tab-diff'].tabIndex, -1);
  ui.diff.focused = false;
  ui.diff.querySelector('.guide-files').children[0].listeners.click();
  assert.equal(ui.diff.focused, true);
  context.onReviewTabKey({key: 'Home', preventDefault() { prevented++; }});
  assert.equal(state.reviewView, 'diff');
  context.boot.mode = 'document';
  context.setReviewView('guided');
  assert.equal(state.reviewView, 'diff');
  context.boot.mode = 'diff';
  state.submitted = true;
  context.setReviewView('guided');
  assert.equal(state.reviewView, 'diff');
  assert.equal(prevented, 2);
});

test('a comment shows once as a card under its last line in both layouts and in Guided', () => {
  for (const layout of ['inline', 'split']) {
    const {context, state, ui} = guidedPage(layout);
    const target = {scope: 'line', repository: '/repo', path: 'src/example.js', side: 'new', start_line: 1, end_line: 1};
    state.threads.push({id: 1, text: '<b>literal</b>', target});
    context.renderDiff();
    context.markThreadedRows();
    const cards = () => ui.diff.querySelectorAll('.thread-card');
    assert.equal(cards().length, 1);
    const row = context.diffRow(0, 2, 'new');
    const anchor = layout === 'split' ? row.parent : row;
    const siblings = anchor.parent.children;
    assert.equal(siblings[siblings.indexOf(anchor) + 1], cards()[0]);
    assert.ok(cards()[0].textContent.includes('<b>literal</b>'));
    context.setReviewView('guided');
    assert.equal(cards().length, 1);
    state.threads = [];
    context.markThreadedRows();
    assert.equal(cards().length, 0);
    assert.equal(context.diffRow(0, 2, 'new').classes.has('threaded'), false);
  }
});

test('screenshot scenarios keep the single pair names and number a list', () => {
  assert.deepEqual(screenshotScenarios({scenario: 'One'}), [
    {scenario: 'One', before_unavailable: undefined, before: 'api/screenshots/before.png', after: 'api/screenshots/after.png'}]);
  assert.deepEqual(screenshotScenarios([{scenario: 'A'}, {scenario: 'B', before_unavailable: 'New'}]), [
    {scenario: 'A', before_unavailable: undefined, before: 'api/screenshots/1-before.png', after: 'api/screenshots/1-after.png'},
    {scenario: 'B', before_unavailable: 'New', before: 'api/screenshots/2-before.png', after: 'api/screenshots/2-after.png'}]);
});

test('markdown view marks changed blocks and places removed runs before the next new line', () => {
  const lines = [
    line('meta', null, null, '@@ -1,6 +1,7 @@'),
    line('context', 1, 1, '# Install'), line('context', 2, 2, ''),
    line('remove', 3, null, 'Run make.'), line('add', null, 3, 'Run install.'), line('add', null, 4, 'Then check.'),
    line('context', 4, 5, ''), line('context', 5, 6, '## Usage'),
    line('remove', 6, null, 'Old tail.'),
  ];
  const blocks = [{kind: 'heading', start: 1, end: 1}, {kind: 'blank', start: 2, end: 2},
    {kind: 'text', start: 3, end: 4}, {kind: 'blank', start: 5, end: 5}, {kind: 'heading', start: 6, end: 6}];
  const view = markdownView(lines, blocks);
  assert.deepEqual(view.map(item => item.kind === 'removed' ? ['removed', item.text, item.from, item.to]
    : [item.block.start, item.changed, item.from, item.to]), [
    [1, false, null, null], [2, false, null, null],
    ['removed', 'Run make.', 3, 3],
    [3, true, 4, 5], [5, false, null, null], [6, false, null, null],
    ['removed', 'Old tail.', 8, 8],
  ]);
});

test('markdown view of a new file marks every block and has no removed runs', () => {
  const lines = [line('add', null, 1, '# A'), line('add', null, 2, ''), line('add', null, 3, 'Body')];
  const view = markdownView(lines, [{kind: 'heading', start: 1, end: 1}, {kind: 'blank', start: 2, end: 2}, {kind: 'text', start: 3, end: 3}]);
  assert.deepEqual(view.map(item => [item.kind, item.changed, item.from, item.to]),
    [['block', true, 0, 0], ['block', true, 1, 1], ['block', true, 2, 2]]);
});

test('a markdown file opens rendered, comments on a changed block and switches to source', () => {
  const lines = [line('context', 1, 1, '# Title'), line('context', 2, 2, ''), line('remove', 3, null, 'Old.'),
    line('add', null, 3, 'New one.'), line('add', null, 4, 'Second.')];
  const blocks = [{kind: 'heading', start: 1, end: 1, source: '# Title'}, {kind: 'blank', start: 2, end: 2, source: ''},
    {kind: 'text', start: 3, end: 4, source: 'New one.\nSecond.'}];
  const {context, state, ui} = page(lines, {path: 'README.md', md_blocks: blocks});
  const items = ui.diff.querySelectorAll('.md-item');
  assert.deepEqual(items.map(item => item.className), ['md-item context', 'md-item removed', 'md-item changed']);
  assert.equal(ui.diff.querySelectorAll('.row').length, 0);
  assert.deepEqual(Array.from(state.changeStops, stop => stop.row), [2, 3]);
  items[2].listeners.click({target: items[2]});
  assert.equal(ui.composer.hidden, false);
  assert.deepEqual({...state.pendingTarget}, {scope: 'line', repository: '/repo', path: 'README.md', side: 'new', start_line: 3, end_line: 4});
  items[1].listeners.click({target: items[1]});
  assert.deepEqual([state.pendingTarget.side, state.pendingTarget.start_line, state.pendingTarget.end_line], ['old', 3, 3]);
  state.threads.push({id: 1, resolved: false, text: 'x', target: {...state.pendingTarget}});
  context.markThreadedRows();
  assert.ok(ui.diff.querySelectorAll('.md-item')[1].classList.contains('threaded'));
  const source = ui.diff.querySelector('.md-view').children[0];
  source.listeners.click();
  assert.equal(ui.diff.querySelectorAll('.md-item').length, 0);
  assert.ok(ui.diff.querySelectorAll('.row').length > 0);
});

test('render keeps every file field the diff view reads', () => {
  const blocks = [{kind: 'heading', start: 1, end: 1, source: '# A'}];
  const file = {repository: '/repo', path: 'README.md', old_path: null, status: 'modified', binary: false, added: 1,
    removed: 0, lines: [], language: 'markdown', text: '# A\n', md_blocks: blocks};
  const state = {data: {criterion: 'c', review_id: 'r'.repeat(12), totals: {files: 1, added: 1, removed: 0},
    repositories: [{root: '/repo', added: 1, removed: 0, files: [file]}]}, expanded: new Set()};
  const nodes = {};
  const context = {state, boot: {mode: 'diff'}, el: id => (nodes[id] ||= new Element()),
    document: {createElement: tag => new Element(tag)}, isLinked: () => false, renderBrief() {}, renderPullRequest() {}, renderAgentChecks() {}, renderFiles() {},
    renderDiff() {}, renderThreads() {}, renderFooter() {}};
  vm.createContext(context);
  vm.runInContext(['repositoryNames', 'render'].map(pageFunction).join('\n'), context);
  context.render();
  assert.equal(JSON.stringify(state.files[0]), JSON.stringify(file));
});

test('the checks of the agent fold only when all of them still hold', () => {
  const ui = Object.fromEntries(['agent-checks', 'agent-checked', 'agent-checked-names', 'agent-check-rows'].map(id => [id, new Element()]));
  new Element().append(ui['agent-checked'], ui['agent-checks']);
  const context = {el: id => ui[id], document: {createElement: tag => new Element(tag)}};
  vm.createContext(context);
  const states = /const AGENT_CHECK_STATES = .*;/.exec(pageSource)[0];
  vm.runInContext(['const MAX_CHANGED_SHOWN = 4;', states, pageFunction('changedFiles'), pageFunction('renderAgentChecks')].join('\n'), context);
  const rows = () => ui['agent-check-rows'].children.map(row => row.children.map(cell => cell.textContent.trim()));
  const comments = {name: 'comments', state: 'checked', results: ['BLOCK: 1 bug', 'OK'], files: []};
  const shown = () => [ui['agent-checked'].hidden, ui['agent-checks'].hidden];

  context.renderAgentChecks([]);
  assert.deepEqual(shown(), [true, true]);
  context.renderAgentChecks([comments, {name: 'bugs', state: 'changed', results: ['OK'], files: [{repository: '/repo', path: 'inside/'}]},
    {name: 'copy', state: 'not-run', results: [], files: []}]);
  assert.deepEqual(shown(), [true, false]);
  assert.deepEqual(rows(), [['comments', 'BLOCK: 1 bug; OK', 'Checked'], ['bugs', 'OK', 'Changed sinceinside/'], ['copy', '', 'Not run']]);
  context.renderAgentChecks([comments]);
  assert.deepEqual(shown(), [false, false]);
  assert.equal(ui['agent-checks'].parent, ui['agent-checked']);
  assert.equal(ui['agent-checked-names'].textContent, 'Checked by the agent: comments');
});

test('the files that changed after a check are named, and only the first few', () => {
  const context = {MAX_CHANGED_SHOWN: 4, document: {createElement: tag => new Element(tag)}, state: {files: [{repository: '/repo', path: 'b.js'}]}, shown: [],
    showFile: index => context.shown.push(index)};
  vm.createContext(context);
  vm.runInContext(pageFunction('changedFiles'), context);
  const named = paths => context.changedFiles(paths.map(path => ({repository: '/repo', path})));
  assert.equal(named(['one/a.js', 'two/a.js', 'src/b.js']).textContent, 'one/a.js two/a.js b.js ');
  assert.equal(named(['1', '2', '3', '4', '5', '6']).textContent, '1 2 3 4 and 2 more');
  named(['b.js']).querySelector('.link').listeners.click();
  assert.deepEqual(context.shown, [0]);
});

test('a file that changed after a check opens in the diff, also from a filter or the guide', () => {
  const {context, state, ui} = page([line('add', null, 1)]);
  state.data = {guide: {authored: false, chapters: [{title: 'All', summary: '', file_indices: [0]}]}};
  state.filter = ui['file-filter'].value = 'other';
  context.setReviewView('guided');
  context.showFile(0);
  assert.deepEqual([state.filter, ui['file-filter'].value, state.reviewView], ['', '', 'diff']);
  assert.ok(ui.diff.querySelector('.file').scrolled);
  context.showFile(-1);
});

function draftService() {
  const service = {draft: null, turn: 0, stamp: null, isGone: false, status: 0};
  const reply = (status, value) => ({status, ok: status < 300, json: async () => plain(value)});
  service.post = async (address, body) => {
    if (service.isGone) throw new Error('gone');
    const url = new URL(address, 'http://shop'), action = url.pathname.split('/').at(-1), turn = Number(url.searchParams.get('turn'));
    if (service.status) return reply(service.status, {});
    if (action === 'activate') return reply(200, {turn: service.turn += 1, stamp: service.stamp, draft: service.draft});
    if (turn !== service.turn) return reply(423, {});
    if (action === 'draft') {
      const number = Number(url.searchParams.get('number'));
      if (service.stamp?.[0] === turn && service.stamp[1] >= number) return reply(409, {});
      Object.assign(service, {draft: JSON.parse(body), stamp: [turn, number]});
      if (service.losesAnswer) throw new Error('lost');
    } else service.done = [action, JSON.parse(body)];
    return reply(204, null);
  };
  service.news = () => ({can_answer: true, takes: true, listens: true, changed: false, ended: null, questions: [], turn: service.turn, revision: 1});
  return service;
}

function draftPage(kept, {url = '/one/', hasMenu = true, service = null} = {}) {
  const ui = Object.fromEntries(['review-comment', 'composer-text', 'composer', 'overlay', 'overlay-more', 'overlay-comments', 'overlay-copy', 'unsaved', 'unsent-discard', 'approve', 'changes', 'cancel', 'unsent', 'unsent-words', 'unsent-copy', 'q-notice', 'composer-where', 'composer-save', 'composer-ask', 'counts', 'chip-comments', 'discard', 'banner', 'banner-text', 'message', 'backdrop', 'q-head', 'q-list'].map(id => [id, new Element()]));
  Object.assign(ui['review-comment'], {value: ''});
  Object.assign(ui['composer-text'], {value: ''});
  ui.composer.hidden = ui.overlay.hidden = ui.unsent.hidden = true;
  const state = {threads: [], data: {}, dialog: null, submitted: false, paused: '', pendingTarget: null};
  const calls = [], posts = [], timers = new Map();
  const localStorage = new Proxy({getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value), removeItem: key => kept.delete(key)},
    {ownKeys: () => [...kept.keys()], getOwnPropertyDescriptor: () => ({enumerable: true, configurable: true})});
  const body = new Element('body'), places = {header: new Element('header'), footer: new Element('footer'), '.rail': hasMenu};
  body.append(places.header, places.footer);
  const context = {state, boot: {url, keepsDraft: Boolean(service), decisionUrl: 'api/decision', mode: 'diff'}, AbortSignal, AbortController, crypto, Date, el: id => ui[id], localStorage,
    setTimeout: run => { timers.set(timers.size + 1, run); return timers.size; }, clearTimeout: id => { timers.set(id, null); },
    postAction: async (address, sent, options) => { posts.push([address.replace(/\?.*/, ''), options.keepalive]); return service.post(address, sent); },
    navigator: {clipboard: {writeText: async text => calls.push('copied ' + text)}}, matchMedia: () => ({matches: false}),
    sessionStorage: {setItem: () => calls.push('session')}, document: {body, querySelector: selector => places[selector], activeElement: null, createElement: tag => new Element(tag)}, calls,
    showThreads() { calls.push('show'); }, paintSelection() {}, followDecision: async word => calls.push(word)};
  vm.createContext(context);
  const questions = pageOf('review-questions.js').replace(/^function (placeQuestions|renderQuestionHead|renderQuestionList)\(/gm, 'function un$1(');
  const make = pageOf('review-guide.js').match(/^function make\([^]*?^}\n\nfunction clickable\([^]*?^}\n/m)[0];
  vm.runInContext(make + 'function placeQuestions() {}\nfunction renderQuestionHead() {}\nfunction renderQuestionList() {}\n' + questions
    + pageSource.slice(pageSource.indexOf('function keepComments('), pageSource.indexOf('function visibleFiles()'))
    + ['hideComposer', 'say', 'unresolvedThreads', 'resolvedThreads', 'reviewText', 'threadLocation', 'countOf', 'renderFooter', 'closeDialog', 'openDialog', 'approve', 'approveWithComments', 'approveNow', 'confirmApprove', 'requestChanges', 'cancelReview', 'hasTextInBox'].map(pageFunction).join('\n')
    + '\nasync ' + pageFunction('sendDecision') + '\nconst rail = null, DECISION_WORDS = {approve: "approved", "request-changes": "requested"}; talk.composer = el("composer");', context);
  const settle = () => new Promise(resolve => setImmediate(resolve));
  const pause = async () => {
    for (let isBusy = true; isBusy;) {
      isBusy = false;
      for (const [id, run] of timers) if (run) { timers.set(id, null); run(); isBusy = true; }
      await settle();
    }
  };
  const write = async text => { ui['review-comment'].value = text; context.keepDraft(); await pause(); };
  const comment = async text => { state.threads.push(threadOf(text)); context.keepDraft(); await pause(); };
  const type = async (text, target = lineTwo) => { if (state.pendingTarget !== target) context.openComposer(target); ui['composer-text'].value = text; context.keepDraft(); await pause(); };
  const words = () => [state.threads.map(({text}) => text), ui['review-comment'].value, ui.composer.hidden ? null : ui['composer-text'].value];
  const hear = (data = service.news()) => { context.news = data; vm.runInContext('takeQuestions(news)', context); };
  const unsent = () => ui.unsent.hidden ? '' : ui['unsent-words'].textContent;
  const notice = () => body.classes.has('paused') ? ui['q-notice'].textContent : '';
  const goOn = async () => { ui['q-notice'].querySelectorAll('button').find(({textContent}) => textContent === 'Continue here').listeners.click(); await settle(); await pause(); };
  return {context, state, ui, calls, posts, pause, settle, write, comment, type, words, hear, unsent, notice, goOn};
}
const plain = value => JSON.parse(JSON.stringify(value));
const lineTwo = {scope: 'line', path: 'cart.txt', start_line: 2, end_line: 2};
const threadOf = (text, more = {}) => ({id: crypto.randomUUID(), resolved: false, text, target: lineTwo, ...more});
const PAUSED_NOTICE = 'You opened this review in another place, so this page is paused.Continue here';

async function opened(service, kept = new Map()) {
  const page = draftPage(kept, {service});
  page.context.restoreDraft();
  await page.context.activate();
  await page.pause();
  return page;
}

test('unsent comments come back in the same review only', () => {
  const kept = new Map();
  const comment = threadOf('Rename this', {resolved: true});
  const first = draftPage(kept);
  first.state.threads.push(comment);
  first.ui['review-comment'].value = 'Almost there';
  first.context.openComposer(lineTwo);
  first.ui['composer-text'].value = 'Half a sent';
  first.context.keepDraft();

  const again = draftPage(kept);
  again.context.restoreDraft();
  assert.deepEqual(plain(again.state.threads), [comment]);
  assert.deepEqual(plain(again.words()), [['Rename this'], 'Almost there', 'Half a sent']);
  assert.deepEqual(plain(again.state.pendingTarget), lineTwo);

  const other = draftPage(kept, {url: '/two/'});
  other.context.restoreDraft();
  assert.equal(other.state.threads.length, 0);

  again.context.dropDraft();
  assert.equal(kept.size, 0);
});

test('unsent comments come back at another address of the same review', async () => {
  const service = draftService();
  const pane = await opened(service);
  assert.deepEqual(pane.posts, [['/one/api/activate', undefined]], 'a page without words sends nothing');
  pane.state.threads.push(threadOf('Rename this'));
  pane.context.keepDraft();
  await pane.write('Almost there');
  await pane.context.sendDraft();
  assert.deepEqual(pane.posts.slice(1), [['/one/api/draft', true]], 'one pause sends once, and the end of the page sends nothing twice');
  await pane.write('x'.repeat(20000));
  assert.equal(pane.posts.at(-1)[1], false, 'a browser refuses a long text that must outlive its page');

  const again = draftPage(new Map(), {service});
  const loads = again.context.activate();
  assert.ok(again.ui['review-comment'].readOnly);
  again.context.approve();
  await loads;
  assert.equal(service.done, undefined, 'nobody approves before the comments are there');
  assert.ok(!again.ui['review-comment'].readOnly);
  assert.deepEqual(plain(again.words()), [['Rename this'], 'x'.repeat(20000), null]);
  await again.pause();
  assert.equal(again.posts.length, 1);
});

test('the page that was opened last is the active one, and Continue here swaps both ways', async () => {
  const service = draftService();
  const pane = await opened(service);
  await pane.comment('Written in the pane');
  const browser = await opened(service);
  pane.hear();
  browser.hear();
  assert.deepEqual([pane.notice(), browser.notice()], [PAUSED_NOTICE, '']);
  assert.equal(pane.unsent(), '');
  assert.equal(pane.ui['q-notice'].parent.tagName, 'FOOTER');
  await browser.comment('Written in the browser');
  await pane.goOn();
  browser.hear();
  assert.deepEqual([pane.notice(), browser.notice()], ['', PAUSED_NOTICE]);
  assert.deepEqual(plain(pane.words()[0]), ['Written in the pane', 'Written in the browser']);
  await browser.goOn();
  pane.hear();
  assert.deepEqual([pane.notice(), browser.notice()], [PAUSED_NOTICE, '']);
});

test('news from before this page continued pauses nothing', async () => {
  const service = draftService();
  const pane = await opened(service);
  await opened(service);
  const old = service.news();
  pane.hear(old);
  await pane.goOn();
  pane.hear(old);
  assert.equal(pane.notice(), '');
});

test('a paused page sends no decision, and a refused one counts as nothing', async () => {
  for (const [press, choice] of [['approve'], ['requestChanges'], ['cancelReview', 'Cancel the review']]) {
    const service = draftService();
    const pane = await opened(service);
    await pane.write(press === 'approve' ? '' : 'Split this');
    await opened(service);
    const kept = plain(service.draft);
    if (choice) pane.context.openDialog = (title, body, actions) => actions.find(({label}) => label === choice).run();
    pane.context[press]();
    await pane.settle();
    assert.equal(pane.posts.at(-1)[0], '/one/api/decision', press);
    assert.deepEqual([service.done, pane.state.submitted, pane.notice(), pane.ui.overlay.hidden], [undefined, false, PAUSED_NOTICE, true], press);
    assert.deepEqual(service.draft, kept);
    const {length} = pane.posts;
    pane.context[press]();
    await pane.context.sendDecision('approve');
    assert.equal(pane.posts.length, length, 'a page that knows it is paused does not try');
  }
});

test('what the active page deleted does not return', async () => {
  const service = draftService();
  const pane = await opened(service);
  await pane.comment('Written in the pane');
  await pane.write('Sell cups');
  await pane.type('Half a sent');
  const browser = await opened(service);
  assert.deepEqual(plain(browser.words()), [['Written in the pane'], 'Sell cups', 'Half a sent']);
  browser.state.threads = [];
  browser.context.hideComposer();
  await browser.write('');
  pane.hear();
  await pane.goOn();
  assert.deepEqual([plain(pane.words()), pane.unsent()], [[[], '', null], '']);
  assert.deepEqual(plain(service.draft), {threads: [], comment: '', typed: null});
});

test('words that the service does not have stay on screen and can be copied', async () => {
  const service = draftService();
  const phone = await opened(service);
  await phone.write('Sell cups');
  service.isGone = true;
  await phone.comment('Written without a connection');
  await phone.write('Sell cups and plates');
  service.isGone = false;
  const laptop = await opened(service);
  await laptop.write('Sell mugs');
  phone.hear();
  const text = 'cart.txt:2\nWritten without a connection\n\nSell cups and plates';
  assert.equal(phone.unsent(), text);
  await phone.ui['unsent-copy'].onclick();
  assert.deepEqual([phone.calls.at(-1), phone.ui['unsent-copy'].textContent], ['copied ' + text, 'Copied']);
  await phone.goOn();
  assert.deepEqual([plain(phone.words()), phone.unsent()], [[[], 'Sell mugs', null], text], 'they stay after Continue here');
  assert.equal(service.draft.comment, 'Sell mugs');
});

test('words that only this page has go to the service when nobody else wrote', async () => {
  const service = draftService();
  const phone = await opened(service);
  service.isGone = true;
  await phone.write('Sell cups');
  service.isGone = false;
  await opened(service);
  phone.hear();
  assert.equal(phone.unsent(), 'Sell cups');
  await phone.goOn();
  assert.deepEqual([phone.unsent(), phone.ui['review-comment'].value, service.draft.comment], ['', 'Sell cups', 'Sell cups']);
});

test('a half-typed question survives a pause', async () => {
  const service = draftService();
  const pane = await opened(service);
  await pane.type('Why two cu', {scope: 'review'});
  const browser = await opened(service);
  pane.hear();
  assert.equal(pane.unsent(), 'Question about Whole change\nWhy two cu');
  await pane.goOn();
  assert.deepEqual([pane.words()[2], pane.unsent()], ['Why two cu', '']);
  browser.hear();
  await browser.goOn();
  await browser.type('Half a comm');
  pane.hear();
  await pane.goOn();
  assert.deepEqual([pane.words()[2], pane.unsent()], ['Half a comm', 'Question about Whole change\nWhy two cu'], 'one box holds one text');
});

test('a reload keeps words that were on their way, also those that were shown to copy', async () => {
  const service = draftService(), kept = new Map();
  const page = await opened(service, kept);
  await page.write('Sell cups');
  service.isGone = true;
  await page.write('Sell cups and plates');
  service.isGone = false;
  const again = await opened(service, kept);
  assert.deepEqual([again.ui['review-comment'].value, service.draft.comment, again.unsent()], ['Sell cups and plates', 'Sell cups and plates', '']);

  service.isGone = true;
  await again.write('Sell plates');
  service.isGone = false;
  await (await opened(service)).write('Sell mugs');
  const third = await opened(service, kept);
  assert.deepEqual([third.ui['review-comment'].value, third.unsent()], ['Sell mugs', 'Sell plates']);
  const fourth = await opened(service, kept);
  assert.deepEqual([fourth.ui['review-comment'].value, fourth.unsent()], ['Sell mugs', 'Sell plates']);
});

test('a page whose first read failed is paused until it can read', async () => {
  const service = draftService();
  await (await opened(service)).comment('Earlier');
  service.isGone = true;
  const page = await opened(service);
  assert.equal(page.notice(), 'Your earlier comments could not be read, so this page is paused.Continue here');
  service.isGone = false;
  await page.goOn();
  assert.deepEqual([page.notice(), plain(page.words()[0])], ['', ['Earlier']]);
});

test('words that were not sent outlive the decision', async () => {
  const service = draftService();
  const page = await opened(service);
  service.isGone = true;
  await page.write('Sell cups');
  service.isGone = false;
  page.context.onDraftChange({key: 'senpai-draft /one/', newValue: 'decided'});
  assert.deepEqual([page.ui['overlay-comments'].textContent, page.ui['overlay-copy'].hidden, page.ui['overlay-more'].textContent],
    ['Sell cups', false, 'These words are not in the decision. Copy them to keep them.']);
  const {calls, isShown, ui} = await decide('approve', {outcome: {state: 'recorded'}, unsent: ['Sell mugs']});
  assert.deepEqual([calls, isShown, ui['overlay-comments'].textContent], [['/one/api/outcome'], true, 'Sell mugs'], 'the page does not leave');
});

test('short words are not taken for a part of other words', () => {
  const {context} = draftPage(new Map());
  const kept = {threads: [threadOf('Rename this', {target: {...lineTwo, path: 'till.txt'}})], comment: 'Do not merge', typed: null};
  assert.deepEqual(plain(context.wordsNotIn(kept, {threads: [], comment: 'merge', typed: {text: 'Rename', target: lineTwo}})), ['cart.txt:2\nRename', 'merge']);
});

test('a second press on Continue here changes nothing', async () => {
  const service = draftService();
  const page = await opened(service);
  await opened(service);
  page.hear();
  const {length} = page.posts;
  page.context.activate();
  await page.goOn();
  assert.equal(page.posts.length, length + 1);
});

test('a page hears of a later one while it continues', async () => {
  const service = draftService();
  const page = await opened(service);
  await opened(service);
  page.hear();
  const continues = page.context.activate();
  await Promise.resolve();
  await opened(service);
  page.hear();
  await continues;
  assert.equal(page.notice(), PAUSED_NOTICE);
});

test('only a review that can be paused reads again on focus, and only once', async () => {
  for (const keepsDraft of [true, false]) {
    const {context} = talkPage();
    let reads = 0;
    Object.assign(context.boot, {keepsDraft});
    Object.assign(context.document, {hidden: false});
    context.fetch = async () => { reads += 1; throw new Error('gone'); };
    context.setTimeout = run => setImmediate(run);
    context.data = talkOf([], {can_answer: false});
    vm.runInContext('talk.data = data; learnIfPaused()', context);
    for (let i = 0; i < 5; i++) await new Promise(resolve => setImmediate(resolve));
    assert.equal(reads, keepsDraft ? 1 : 0);
  }
});

test('a decision from before a pause never counts', async () => {
  const service = draftService();
  const pane = await opened(service);
  const {post} = service;
  let arrives;
  service.post = (address, body) => address.includes('decision') ? new Promise((resolve, reject) => { arrives = () => post(address, body).then(resolve, reject); }) : post(address, body);
  pane.context.approve();
  await (await opened(service)).comment('Do not ship this');
  pane.hear();
  await pane.goOn();
  assert.equal(pane.state.isDeciding, false, 'the person can decide again');
  arrives();
  await pane.settle();
  assert.deepEqual([service.done, pane.notice(), pane.state.submitted], [undefined, '', false], 'its refusal does not pause the page of now');
});

test('words that were sent, and deleted elsewhere, do not return by themselves', async () => {
  const service = draftService();
  const pane = await opened(service);
  service.losesAnswer = true;
  await pane.comment('Rename this');
  service.losesAnswer = false;
  const browser = await opened(service);
  browser.state.threads = [];
  await browser.write('');
  pane.hear();
  await pane.goOn();
  assert.deepEqual([plain(pane.words()[0]), pane.unsent(), plain(service.draft.threads)], [[], 'cart.txt:2\nRename this', []]);
});

test('an answer that was lost costs no words when nobody else wrote', async () => {
  const service = draftService(), kept = new Map();
  const pane = await opened(service, kept);
  service.losesAnswer = true;
  await pane.write('Sell cups');
  service.losesAnswer = false;
  service.isGone = true;
  await pane.write('Sell mugs');
  service.isGone = false;
  const again = await opened(service, kept);
  assert.deepEqual([again.ui['review-comment'].value, again.unsent(), service.draft.comment], ['Sell mugs', '', 'Sell mugs']);
});

test('the active page says that words are not saved, and tries again when it is used', async () => {
  const service = draftService();
  const page = await opened(service);
  const said = () => page.ui.unsaved.hidden ? '' : page.ui.unsaved.textContent;
  service.isGone = true;
  await page.write('Sell cups');
  assert.match(said(), /^Your last words are not saved yet\./);
  assert.ok(page.state.submitted === false && vm.runInContext('Boolean(draft.problem)', page.context));
  service.isGone = false;
  await page.context.sendAfterLast();
  assert.deepEqual([said(), service.draft.comment], ['', 'Sell cups']);
  service.status = 413;
  await page.write('x'.repeat(300000));
  assert.match(said(), /too long to save/);
  service.status = 0;
  await page.write('Sell cups');
  assert.equal(said(), '');
  assert.match(pageSource, /beforeunload[^]{0,160}draft\.problem/);
  assert.match(pageSource, /\["focus", "online"\]\) window\.addEventListener\(event, sendAfterLast\)/);
});

test('a decision waits for the text in the box', async () => {
  for (const [press, words] of [['approve', ''], ['requestChanges', 'Split this']]) {
    const page = await opened(draftService());
    await page.write(words);
    await page.type('This breaks the');
    page.context[press]();
    await page.settle();
    assert.equal(page.posts.some(([address]) => address.includes('decision')), false, press);
    assert.match(page.ui.message.textContent, /^Your comment is not added yet\./);
    assert.ok(page.ui.composer.scrolled && page.ui['composer-text'].focused);
    page.context.openComposer({scope: 'review'}, 'ask');
    page.ui['composer-text'].value = 'Why two cu';
    page.context[press]();
    assert.match(page.ui.message.textContent, /^Your question is not asked yet\./);
    page.context.hideComposer();
    page.context[press]();
    await page.settle();
    assert.equal(page.posts.at(-1)[0], '/one/api/decision');
  }
  const page = await opened(draftService());
  await page.type('This breaks the');
  let asked;
  page.context.openDialog = (_, body) => { asked = body; };
  page.context.cancelReview();
  assert.match(asked, /^1 comment will be lost/);
});

test('a question that is typed but not asked says that it is not saved', async () => {
  const page = await opened(draftService());
  const said = () => page.ui.unsaved.hidden ? '' : page.ui.unsaved.textContent;
  page.context.openComposer({scope: 'review'}, 'ask');
  assert.equal(said(), '');
  page.ui['composer-text'].value = 'Why two cu';
  page.context.showUnsavedNotice();
  assert.equal(said(), 'Your question is not saved until you ask it.');
  page.context.hideComposer();
  assert.equal(said(), '');
  await page.type('Half a comm');
  page.context.showUnsavedNotice();
  assert.equal(said(), '', 'a comment on a line is in the draft');
  assert.match(pageSource, /el\("composer-text"\)\.addEventListener\("input", [^\n]*showUnsavedNotice\(\)/);
});

test('no decision before the review has loaded', async () => {
  const page = await opened(draftService());
  const areOff = () => ['approve', 'changes', 'cancel'].map(id => Boolean(page.ui[id].disabled));
  page.state.data = null;
  page.context.renderFooter();
  assert.deepEqual(areOff(), [true, true, true]);
  page.state.data = {};
  page.context.renderFooter();
  assert.deepEqual(areOff(), [false, false, false]);
  for (const id of ['approve', 'changes', 'cancel']) assert.match(pageSource, new RegExp('<button id="' + id + '"[^>]* disabled>'));
});

test('a paused page whose review ended says so after Continue here', async () => {
  const service = draftService();
  const page = await opened(service);
  await opened(service);
  page.hear({...service.news(), can_answer: false});
  service.status = 409;
  page.context.askOutcome = async () => ({state: 'recorded'});
  page.context.readReview = async () => ({ok: true, status: 200, json: async () => ({...service.news(), can_answer: false, ended: 'request-changes'})});
  await page.goOn();
  await page.settle();
  assert.equal(page.notice(), '');
  assert.match(page.ui['q-notice'].textContent, /^This review is over\. Changes were requested\./);
});

test('a preloaded page takes the review from nobody', async () => {
  const service = draftService();
  await opened(service);
  const preload = draftPage(new Map(), {service});
  let shown;
  Object.assign(preload.context.document, {prerendering: true, addEventListener: (_, run) => { shown = run; }});
  const loads = preload.context.activate();
  await preload.settle();
  assert.deepEqual(preload.posts, []);
  shown();
  await loads;
  assert.equal(preload.posts.length, 1);
});

test('a decided review gets no draft back', async () => {
  const kept = new Map(), service = draftService();
  service.draft = {threads: [threadOf('Old')], comment: '', typed: null};
  const {context, state, posts, pause} = draftPage(kept, {service});
  const loads = context.activate();
  state.submitted = true;
  await loads;
  assert.deepEqual([state.threads.length, kept.size], [0, 0]);
  Object.assign(state, {submitted: false, paused: ''});
  context.keepDraft();
  state.submitted = true;
  await pause();
  assert.equal(posts.length, 1);
});

test('a page without the service sends no draft', async () => {
  const {context, posts, write, notice} = draftPage(new Map());
  await context.activate();
  await write('Only here');
  assert.deepEqual([posts, notice()], [[], '']);
});

test('a page sends when it is left', () => {
  const closing = pageSource.slice(pageSource.indexOf('addEventListener("pagehide"'));
  assert.ok(closing.indexOf('sendDraft();') < closing.indexOf('state.submitted = true;'));
  assert.ok(pageSource.includes('"visibilitychange", sendAfterLast)'));
});

test('a damaged draft leaves an empty review', () => {
  for (const text of ['{"threads": 3', '{"threads":3}', '{"comment":"x"}', '{"threads":[null],"comment":""}', '{"threads":[{"id":"1"}],"comment":""}', '{"threads":[],"comment":"x","typed":{"text":"y"}}', 'null']) {
    const {context, state, ui} = draftPage(new Map([['senpai-draft /one/', text]]));
    context.restoreDraft();
    assert.equal(state.threads.length, 0, text);
    assert.equal(ui['review-comment'].value, '', text);
  }
});

test('a decision ends the review in the other tabs', () => {
  const kept = new Map();
  const {context, state, ui} = draftPage(kept);
  context.onDraftChange({key: 'senpai-draft /two/', newValue: 'decided'});
  assert.equal(state.submitted, false);
  context.onDraftChange({key: 'senpai-draft /one/', newValue: 'decided'});
  assert.ok(state.submitted && !ui.overlay.hidden);
  context.keepDraft();
  assert.equal(kept.size, 0);
});

async function decide(decision, {hasMenu = true, post = {ok: true}, outcome = null, comments = [], clipboard = [], readyFor = null, unsent = []} = {}) {
  const node = () => ({textContent: '', hidden: true, value: ''});
  const ui = Object.fromEntries(['review-comment', 'overlay', 'overlay-title', 'overlay-more', 'overlay-comments', 'overlay-copy'].map(id => [id, node()]));
  const kept = new Map(), said = [], calls = [];
  const context = {el: id => ui[id], state: {threads: comments, submitted: false}, boot: {url: '/one/', decisionUrl: 'api/decision'}, PHONE: false, OUTCOME_MS: 1000, navigator: {clipboard: {writeText: async text => { if (!clipboard) throw new Error('blocked'); clipboard.push(text); }}}, getSelection: () => ({selectAllChildren: node => calls.push(node)}), AbortSignal,
    rail: hasMenu, draft: {turn: 1, problem: ''}, dropDraft() {}, say: text => said.push(text), postAction: async () => post,
    sessionStorage: {setItem: (key, value) => kept.set(key, value)}, window: {close: () => calls.push('close')}, location: {replace: to => calls.push(to)},
    fetch: async url => {
      calls.push(url);
      if (readyFor) readyFor(ui, kept);
      if (outcome instanceof Error) throw outcome;
      return {ok: outcome !== null, json: async () => outcome};
    }};
  vm.createContext(context);
  context.questionsAsComments = () => [];
  context.unsentWords = () => unsent;
  const words = pageSource.slice(pageSource.indexOf('const DECISION_WORDS = {'), pageSource.indexOf('async function followDecision'));
  vm.runInContext(words + readingFunctions() + '\n' + ['showOverlay', 'leave', 'keepComments', 'offerUnsent', 'offerCopy', 'isClosed', 'threadLocation'].map(pageFunction).concat(['askOutcome', 'followDecision', 'sendChange', 'sendDecision'].map(name => 'async ' + pageFunction(name))).join('\n'), context);
  await context.sendDecision(decision);
  return {title: ui['overlay-title'].textContent, more: ui['overlay-more'].textContent, isShown: !ui.overlay.hidden, toast: kept.get('senpai-said'), calls, said, ui};
}

test('the page says Approved only when the client has recorded it', async () => {
  let before = '';
  const good = await decide('approve', {outcome: {state: 'recorded'}, readyFor: (ui, kept) => { before = ui['overlay-title'].textContent + kept.size; }});
  assert.equal(before, 'Approval sent0');
  assert.equal(good.toast, 'Approved.');
  assert.deepEqual(good.calls, ['/one/api/outcome', 'close', '/']);
  const alone = await decide('approve', {outcome: {state: 'recorded'}, hasMenu: false});
  assert.match(alone.title, /^Approved\./);
  assert.deepEqual(alone.calls, ['/one/api/outcome', 'close']);
});

test('a refused approval stays on the page with its reason', async () => {
  const page = await decide('approve', {outcome: {state: 'refused', reason: 'The code changed while the review was open.'}});
  assert.equal(page.title, 'Not approved');
  assert.match(page.more, /^The code changed while the review was open\. .*new review/);
  assert.ok(page.isShown && !page.toast);
  assert.deepEqual(page.calls, ['/one/api/outcome']);
});

test('an approval without an answer is not called approved', async () => {
  for (const outcome of [{state: 'unknown'}, {}, null, new Error('gone')]) {
    const page = await decide('approve', {outcome});
    assert.equal(page.title, 'Approval sent, not confirmed');
    assert.match(page.more, /Ask your agent/);
    assert.ok(page.isShown && !page.toast);
    assert.deepEqual(page.calls, ['/one/api/outcome']);
  }
});

test('a cancelled review and a refused decision need no second answer', async () => {
  assert.deepEqual((({toast, calls}) => [toast, calls])(await decide('cancelled')), ['Review cancelled.', ['close', '/']]);
  const refused = await decide('approve', {post: {ok: false, status: 409, statusText: '', json: async () => ({error: 'too late'})}});
  assert.deepEqual([refused.said, refused.calls, refused.isShown], [['too late'], [], false]);
});

const twoComments = [
  {text: 'Sell mugs instead', target: {scope: 'line', path: 'cart.txt', side: 'new', start_line: 2, end_line: 3}},
  {text: 'Too many plates', target: {scope: 'review'}},
];
const copied = 'cart.txt:2-3 (new)\nSell mugs instead\n\nwhole review\nToo many plates';

test('the page says Changes requested only when the client has recorded it', async () => {
  let before = '';
  const good = await decide('request-changes', {outcome: {state: 'recorded'}, comments: twoComments, readyFor: (ui, kept) => { before = ui['overlay-title'].textContent + kept.size; }});
  assert.equal(before, 'Request sent0');
  assert.equal(good.toast, 'Changes requested.');
  assert.deepEqual(good.calls, ['/one/api/outcome', 'close', '/']);
  assert.ok(good.ui['overlay-comments'].hidden && good.ui['overlay-copy'].hidden);
});

test('a request that failed or got no answer keeps the comments to copy', async () => {
  const refused = {state: 'refused', reason: 'The approval ledger could not be written.'};
  for (const [outcome, title, more] of [[refused, 'Request failed', /^The approval ledger could not be written\. /], [{state: 'unknown'}, 'Request sent, not confirmed', /cannot tell/], [new Error('gone'), 'Request sent, not confirmed', /cannot tell/]]) {
    const clipboard = [];
    const page = await decide('request-changes', {outcome, comments: twoComments, clipboard});
    assert.equal(page.title, title);
    assert.match(page.more, more);
    assert.ok(page.isShown && !page.toast);
    assert.deepEqual(page.calls, ['/one/api/outcome']);
    assert.ok(!page.ui['overlay-comments'].hidden && !page.ui['overlay-copy'].hidden);
    assert.equal(page.ui['overlay-comments'].textContent, copied);
    await page.ui['overlay-copy'].onclick();
    assert.deepEqual([clipboard, page.ui['overlay-copy'].textContent], [[copied], 'Copied']);
  }
  const blocked = await decide('request-changes', {outcome: refused, comments: twoComments, clipboard: null});
  await blocked.ui['overlay-copy'].onclick();
  assert.match(blocked.ui['overlay-copy'].textContent, /^Not copied\./);
  assert.equal(blocked.calls.at(-1), blocked.ui['overlay-comments']);
});

test('without the menu a draft stays in its tab', () => {
  const kept = new Map();
  const {context, calls} = draftPage(kept, {hasMenu: false});
  context.keepDraft();
  assert.equal(kept.size, 0);
  assert.deepEqual(calls, ['session']);
});

test('only old and damaged drafts are removed', () => {
  const day = 24 * 3600 * 1000;
  const draft = days => JSON.stringify({threads: [], comment: 'x', saved: Date.now() - days * day});
  const kept = new Map([['senpai-draft /new/', draft(1)], ['senpai-draft /old/', draft(8)], ['senpai-draft /bad/', '{'], ['senpai-key', 'secret']]);
  draftPage(kept).context.dropOldDrafts();
  assert.deepEqual([...kept.keys()], ['senpai-draft /new/', 'senpai-key']);
});

test('the comments are there before the review can load or be approved', () => {
  assert.ok(pageSource.lastIndexOf('restoreDraft();') < pageSource.indexOf('Promise.all([loadReview(), activate()])'));
});

test('the diff keeps the mode of a file that is not a plain one', () => {
  const context = {};
  vm.createContext(context);
  vm.runInContext(pageFunction('isRepeatedHeader'), context);
  const hides = text => context.isRepeatedHeader({type: 'meta', text});
  assert.ok(hides('index 5c17798..34ed534') && hides('index 5c17798..34ed534 100644'));
  assert.ok(!hides('index 5c17798..34ed534 120000') && !hides('index 5c17798..34ed534 100755'));
});

test('the header names each repository and says when only a part is reviewed', () => {
  const context = {};
  vm.createContext(context);
  vm.runInContext(pageFunction('repositoryNames'), context);
  const names = repositories => context.repositoryNames(repositories);
  assert.equal(names([{root: '/code/shop'}]), 'shop');
  assert.equal(names([{root: '/a/shop'}, {root: '/b/shop'}, {root: '/b/till'}]), '/a/shop · /b/shop · till');
  assert.equal(names([{root: '/code/shop', range: {base: 'main', head: 'discount'}, paths: ['src', 'docs']}]), 'shop discount, only src, docs');
  assert.equal(names([{root: '/code/shop', staged: ['cart.js']}]), 'shop, only the staged part of cart.js');
});

test('the diff leaves out only the header lines that repeat the file name', () => {
  const hunk = text => line('meta', null, null, text);
  const lines = [hunk('diff --git a/x.sh b/x.sh'), hunk('old mode 100644'), hunk('new mode 100755'), hunk('index 1..2 100644'), hunk('--- a/x.sh'),
    hunk('+++ b/x.sh'), hunk('@@ -1 +1 @@'), line('remove', 1, null, '-- a note'), line('add', null, 1, '++ a note')];
  const {context, ui} = page(lines);
  for (const view of ['inline', 'split']) {
    context.setDiffView(view);
    const shown = ui.diff.querySelectorAll('.row').filter(row => !row.classes.has('blank')).map(row => row.querySelector('.code').textContent);
    assert.deepEqual(shown, ['old mode 100644', 'new mode 100755', '@@ -1 +1 @@', '-- a note', '++ a note'], view);
  }
});

function sender(dataset, answer = {ok: true, status: 200}) {
  const calls = [], moves = [];
  const context = vm.createContext({document: {documentElement: {dataset}}, location: {reload: () => moves.push('reload')}, fetch: async (url, options) => {
    calls.push({url, ...options});
    return answer;
  }});
  vm.runInContext(pageOf('send.js') + '\nObject.assign(globalThis, {readFrom, postAction});', context);
  return {calls, moves, read: context.readFrom, post: context.postAction};
}

test('a phone says that a request comes from its own page', async () => {
  const {calls, post} = sender({phone: ''});
  await post('api/answer', '{}', {credentials: 'omit', headers: {'X-Senpai-Key': 'key'}});
  assert.deepEqual(plain(calls), [{url: 'api/answer', method: 'POST', cache: 'no-store', credentials: 'same-origin', referrerPolicy: 'same-origin',
    headers: {'X-Senpai-Key': 'key', 'Senpai-Page': '1'}, body: '{}'}]);
});

test('a phone that was removed goes to the page that adds it, and loses no typed words', async () => {
  const signedOut = {ok: false, status: 401};
  const phone = sender({phone: ''}, signedOut);
  await phone.post('api/answer', '{}');
  assert.deepEqual(phone.moves, [], 'an answer that was refused stays on the screen');
  await phone.read('api/works');
  assert.deepEqual(phone.moves, ['reload']);
  const computer = sender({}, signedOut);
  await computer.read('api/works');
  assert.deepEqual(computer.moves, []);
});

test('a phone page that stays open gets the Documents link with the first folder', () => {
  const node = more => ({querySelector: () => null, append() {}, setAttribute() {}, removeAttribute() {}, ...more});
  const links = ['you', 'documents', 'phones'].map(place => node({dataset: {place}, hidden: place !== 'you'}));
  const context = vm.createContext({document: {querySelectorAll: () => links, createElement: () => node(), getElementById: () => ({replaceChildren() {}})}});
  vm.runInContext(pageOf('rail.js'), context);
  const isHidden = documents => {
    context.showRail({works: [], items: [], agents: [], ...documents}, '', {place: 'you'});
    return links[1].hidden;
  };
  assert.deepEqual([isHidden({documents: false}), isHidden({documents: true}), isHidden({}), isHidden({documents: false})], [true, false, false, true]);
});

function phonesPage(storage = new Map(), more = {}) {
  const document = {visibilityState: 'visible', createElement: () => ({})};
  const localStorage = {getItem: key => storage.get(key) ?? null, setItem: (key, value) => storage.set(key, value)};
  const context = vm.createContext({document, localStorage, ...more});
  vm.runInContext(pageOf('rail.js'), context);
  const menu = (...phones) => {
    let number;
    context.showPhonesLink({querySelector: () => null, append: small => { number = small.textContent; }}, {added: phones.map(phone => phone.added)});
    return number;
  };
  const visit = () => {
    const marked = new Set();
    return (...phones) => {
      context.seePhones(phones, marked);
      return phones.filter(phone => marked.has(vm.runInContext('phoneKey', context)(phone))).map(phone => phone.name);
    };
  };
  return {document, storage, menu, visit};
}
const laptop = {name: 'shop', added: '2020-01-02T03:04:05Z'};
const tablet = {name: 'counter', added: '2020-02-03T04:05:06Z'};

test('an unseen phone is new however long ago it was added', () => {
  const page = phonesPage();
  assert.equal(page.menu(laptop, tablet), '2 new');
  assert.deepEqual(page.visit()(laptop, tablet), ['shop', 'counter']);
});

test('a seen phone keeps its mark for that visit only, and the menu counts it at once', () => {
  const page = phonesPage();
  const stay = page.visit();
  stay(laptop);
  assert.equal(page.menu(laptop), 1);
  assert.deepEqual(stay(laptop), ['shop']);
  assert.deepEqual(stay(laptop, tablet), ['shop', 'counter']);
  assert.deepEqual(page.visit()(laptop, tablet), []);
});

test('a phone that is added again under the same name is new again, and gone phones are dropped', () => {
  const page = phonesPage();
  page.visit()(laptop, tablet);
  const again = {name: laptop.name, added: '2020-03-04T05:06:07Z'};
  assert.equal(page.menu(again, tablet), '1 new');
  assert.deepEqual(page.visit()(again), ['shop']);
  assert.deepEqual(JSON.parse([...page.storage.values()][0]), [[again.name, again.added]]);
});

test('the mark stays when the storage cannot be read', () => {
  const refuse = () => { throw new Error('SecurityError'); };
  for (const page of [phonesPage(new Map(), {localStorage: {getItem: refuse, setItem: refuse}}),
    phonesPage(new Map([['senpai-seen-phones', 'not json']]), {localStorage: {getItem: () => '{"a":1}', setItem: refuse}})]) {
    assert.deepEqual(page.visit()(laptop), ['shop']);
    assert.deepEqual(page.visit()(laptop), ['shop']);
    assert.equal(page.menu(laptop), '1 new');
  }
});

test('a hidden page has not shown a phone', () => {
  const page = phonesPage();
  page.document.visibilityState = 'hidden';
  assert.deepEqual(page.visit()(laptop), ['shop']);
  assert.equal(page.menu(laptop), '1 new');
  page.document.visibilityState = 'visible';
  page.visit()(laptop);
  assert.equal(page.menu(laptop), 1);
});

test('the page of the computer sends as before', async () => {
  const {calls, post} = sender({});
  await post('api/answer', '{}', {credentials: 'omit'});
  assert.deepEqual(calls.map(call => ({...call})), [{url: 'api/answer', method: 'POST', cache: 'no-store', credentials: 'omit', body: '{}'}]);
});

const pageOf = name => fs.readFileSync(path.join(__dirname, '../assets/' + name), 'utf8');

test('a lost answer is maybe done', async () => {
  const lost = vm.createContext({document: {documentElement: {dataset: {}}}, fetch: async () => { throw new TypeError('Failed to fetch'); }});
  vm.runInContext(pageOf('send.js'), lost);
  await assert.rejects(lost.postAction('api/answer', '{}'), /maybe/);
});

test('a decision without an answer is maybe sent', async () => {
  const said = [];
  const context = vm.createContext({state: {threads: []}, boot: {url: '/review/', decisionUrl: 'api/doc-decision'},
    el: () => ({value: ''}), say: text => said.push(text), postAction: async () => { throw new Error('lost'); }});
  vm.runInContext('const draft = {turn: 1};' + pageFunction('isClosed') + '\nasync ' + pageFunction('sendChange') + '\nasync ' + pageFunction('sendDecision'), context);
  assert.equal(await context.sendDecision('approve'), false);
  assert.match(said[0], /maybe sent.*For you/);
});

function fakeNode(tag, text, children) {
  const node = {tag, textContent: text, children, disabled: false, hidden: false, open: false, dataset: {}, listeners: {},
    setAttribute() {}, append() {}, remove() {}, focus() {}, showModal() { node.open = true; }, close() { node.open = false; },
    addEventListener(name, run) { node.listeners[name] = run; }};
  return node;
}

function addPage(start, answers) {
  const page = pageOf('phone.html');
  const nodes = {}, timers = [], sent = [];
  const views = [...page.matchAll(/<section data-view="([a-z]+)" hidden>([\s\S]*?)<\/section>/g)].map(([, name, inside]) => {
    const problem = inside.includes('class="problem"') ? fakeNode('p', '', []) : null;
    const asking = inside.includes('data-ask') ? fakeNode('button', '', []) : null;
    return Object.assign(fakeNode('section', '', []), {dataset: {view: name}, problem, asking, querySelector: () => problem});
  });
  const problems = views.map(view => view.problem).filter(Boolean);
  const document = {hidden: false, documentElement: {dataset: {phone: ''}}, addEventListener() {}, getElementById: id => nodes[id] ??= fakeNode('p', '', []),
    querySelectorAll: query => ({'[data-view]': views, '.problem': problems, '[data-ask]': views.map(view => view.asking).filter(Boolean)})[query]};
  const moves = [];
  const context = vm.createContext({document, setInterval: run => timers.push(run), matchMedia: () => ({matches: true}),
    location: {hash: '', pathname: '/', reload: () => moves.push('reload')},
    navigator: {userAgent: 'iPhone', standalone: true},
    fetch: async url => {
      sent.push(url);
      const said = answers[url];
      if (!said) throw new TypeError('Load failed');
      return {ok: said.status === 200, status: said.status, json: async () => said.body};
    }});
  vm.runInContext(page.match(/<script[^>]*>([\s\S]*)<\/script>/)[1].replace('__SENPAI_SEND__', pageOf('send.js')).replace('__SENPAI_ADD_VIEW__', start), context);
  const shown = () => views.find(view => !view.hidden);
  return {nodes, sent, moves, document, shown: () => shown().dataset.view, problem: () => shown().problem.hidden ? '' : shown().problem.textContent,
    ask: () => shown().asking.listeners.click(), settle: () => new Promise(setImmediate), look: () => Promise.all(timers.map(run => run()))};
}

const shopAnswers = () => ({'/phone/ask': {status: 200}, '/phone/ask/wait': {status: 200, body: {state: 'waiting', number: 47}}, '/phone/ask/stop': {status: 200}});

test('a phone asks when it opens, and looks for the answer only while the number is in front', async () => {
  const answers = shopAnswers();
  const page = addPage('start', answers);
  await page.settle();
  assert.deepEqual([page.shown(), page.nodes.number.textContent, page.sent], ['waiting', 47, ['/phone/ask', '/phone/ask/wait']]);
  page.document.hidden = true;
  await page.look();
  assert.equal(page.sent.length, 2, 'a page behind another app asks nothing');
  page.document.hidden = false;
  delete answers['/phone/ask/wait'];
  await page.look();
  assert.deepEqual([page.shown(), page.problem()], ['waiting', 'Your computer does not answer. Check that it is awake.']);
  answers['/phone/ask/wait'] = {status: 200, body: {state: 'refused'}};
  await page.look();
  assert.deepEqual([page.shown(), page.moves], ['refused', []]);
  answers['/phone/ask'] = {status: 403, body: {error: 'no'}};
  await page.ask();
  assert.deepEqual([page.shown(), page.problem()], ['refused', 'Your computer does not wait for a phone yet.']);
  answers['/phone/ask'] = {status: 429, body: {error: 'Too many phones ask now.'}};
  await page.ask();
  assert.equal(page.problem(), 'Too many phones ask now.');
  Object.assign(answers, shopAnswers(), {'/phone/ask/wait': {status: 200, body: {state: 'in'}}});
  await page.ask();
  assert.deepEqual(page.moves, ['reload']);
});

test('a phone that was refused or opens too early asks only when the person says so', async () => {
  for (const start of ['refused', 'closed', 'waiting']) {
    const page = addPage(start, shopAnswers());
    await page.settle();
    assert.deepEqual([page.shown(), page.sent], [start, []]);
  }
  const early = addPage('closed', {'/phone/ask': {status: 403, body: {error: 'no'}}});
  await early.ask();
  assert.deepEqual([early.shown(), early.problem()], ['closed', 'Your computer does not wait for a phone yet.']);
});

test('a phone that stops asks again only after a tap, and a first request that fails says why', async () => {
  const answers = shopAnswers();
  const page = addPage('start', answers);
  await page.settle();
  await page.nodes.stop.listeners.click();
  await page.look();
  assert.deepEqual([page.shown(), page.sent.at(-1)], ['start', '/phone/ask/stop']);
  await page.ask();
  assert.equal(page.shown(), 'waiting');
  const asleep = addPage('start', {});
  await asleep.settle();
  assert.deepEqual([asleep.shown(), asleep.problem()], ['start', 'Your computer does not answer. Check that it is awake, then try again.']);
});

const palettes = name => {
  const css = pageOf(name).match(/:root\s*\{[^}]*\}/g).slice(0, 2);
  assert.equal(css.length, 2, name + ' has a light and a dark palette');
  return css.map(block => Object.fromEntries([...block.matchAll(/--([a-z-]+):\s*(#[0-9a-f]{3,6})\b/g)]
    .map(([, token, colour]) => [token, colour.length === 4 ? colour.replace(/[0-9a-f]/g, '$&$&') : colour])));
};
const GREYS = ['bg', 'surface', 'raised', 'sunken', 'code-bg', 'fg', 'muted', 'faint', 'line', 'line-soft', 'grid', 'tok-com'];

test('every page draws its greys without a warm tint', () => {
  for (const name of ['look.css', 'review-page.html', 'notice.html', 'phone.html', 'guide-diagram.html']) {
    for (const palette of palettes(name)) {
      for (const token of GREYS.filter(token => palette[token])) {
        const [red, , blue] = palette[token].match(/[0-9a-f]{2}/g).map(part => parseInt(part, 16));
        assert.ok(blue >= red, `${name} --${token} ${palette[token]}`);
      }
    }
  }
  for (const name of ['look.css', 'review-page.html', 'work.html']) {
    for (const [shade, red, blue] of pageOf(name).matchAll(/rgba?\((\d+)[ ,]+\d+[ ,]+(\d+)/g)) {
      assert.ok(Number(blue) >= Number(red), `${name} ${shade}`);
    }
  }
});

test('a page with its own palette uses the shared colours', () => {
  const shared = palettes('look.css');
  for (const name of ['notice.html', 'phone.html', 'guide-diagram.html']) {
    palettes(name).forEach((palette, dark) => {
      for (const [token, colour] of Object.entries(palette)) {
        if (shared[dark][token]) assert.equal(colour, shared[dark][token], `${name} --${token}`);
      }
    });
  }
});

const {mapLayout, snippetRows, gateStates, isInVersion} = require('../assets/review-guide.js');
const arrow = (from, to) => ({from, to});
const rowsOf = ({places}) => Object.entries(places).reduce((rows, [box, place]) => {
  (rows[place.row] ||= []).push(box);
  return rows;
}, []);

test('a map puts each box under the boxes that point to it, and a source next to its target', () => {
  const boxes = ['laptop', 'phone', 'tunnel', 'door', 'side', 'list', 'page'];
  const arrows = [arrow('laptop', 'door'), arrow('phone', 'tunnel'), arrow('tunnel', 'side'), arrow('list', 'side'), arrow('door', 'page'), arrow('side', 'page')];
  const layout = mapLayout(boxes, arrows);
  assert.equal(layout.columns, 3);
  assert.deepEqual(rowsOf(layout).map(row => row.sort()), [['laptop', 'phone'], ['door', 'list', 'tunnel'], ['side'], ['page']]);
  assert.deepEqual(layout.arrows.map(({from, to, isBack}) => [from, to, isBack]), arrows.map(({from, to}) => [from, to, false]));
});

test('a map never has more than three boxes in a row, two boxes in one place, or an arrow over a box', () => {
  let seed = 7;
  const random = limit => (seed = (seed * 48271) % 2147483647) % limit;
  for (let round = 0; round < 400; round++) {
    const boxes = Array.from({length: 1 + random(12)}, (_, i) => 'b' + i);
    const arrows = Array.from({length: random(25)}, () => arrow(boxes[random(boxes.length)], boxes[random(boxes.length)])).filter(({from, to}) => from !== to);
    const layout = mapLayout(boxes, arrows);
    assert.deepEqual(Object.keys(layout.places).sort(), [...boxes].sort());
    const taken = new Set();
    for (const {row, column, span} of Object.values(layout.places)) {
      for (let at = column; at < column + span; at++) {
        assert.ok(at >= 0 && at < layout.columns && layout.columns <= 3);
        assert.ok(!taken.has(row + ':' + at), 'two boxes in one place');
        taken.add(row + ':' + at);
      }
    }
    assert.equal(layout.arrows.length, arrows.length);
    for (const {from, to, isBack, lanes} of layout.arrows) {
      const [start, end] = [layout.places[from].row, layout.places[to].row];
      assert.equal(isBack, start > end);
      assert.notEqual(start, end);
      assert.equal(lanes.length, Math.abs(end - start) - 1);
      lanes.forEach((lane, k) => {
        const row = start + (isBack ? -1 : 1) * (k + 1);
        const isCrossed = Object.values(layout.places).some(place => place.row === row && lane >= place.column && lane <= place.column + place.span - 1);
        assert.ok(!isCrossed, 'an arrow runs over a box');
      });
    }
  }
});

test('a map can hold a loop', () => {
  const layout = mapLayout(['a', 'b', 'c'], [arrow('a', 'b'), arrow('b', 'c'), arrow('c', 'a')]);
  assert.deepEqual(rowsOf(layout), [['a'], ['b'], ['c']]);
  assert.deepEqual(layout.arrows.map(({isBack}) => isBack), [false, false, true]);
});

test('only lines of the diff can take a comment from a snippet', () => {
  const lines = [line('meta', null, null), line('context', 4, 4), line('remove', 5, null), line('add', null, 5)];
  assert.deepEqual(snippetRows(lines, {side: 'after', lines: [3, 5], rows: ['x', 'y', 'z']}),
    [{number: 3, text: 'x', index: null}, {number: 4, text: 'y', index: 1}, {number: 5, text: 'z', index: 3}]);
  assert.deepEqual(snippetRows(lines, {side: 'before', lines: [5, 5], rows: ['old']}), [{number: 5, text: 'old', index: 2}]);
});

test('a case passes each question before the one that stops it', () => {
  const gates = ['a', 'b', 'c'];
  assert.deepEqual(gateStates(gates, {stops_at: 'b'}), ['pass', 'stop', 'idle']);
  assert.deepEqual(gateStates(gates, {}), ['pass', 'pass', 'pass']);
  assert.deepEqual(['new', 'changed', 'same', 'removed'].map(kind => [isInVersion(kind, true), isInVersion(kind, false)]),
    [[true, false], [true, true], [true, true], [false, true]]);
});

function linkedPage() {
  const setup = page([line('meta', null, null, '@@ -3,2 +3,2 @@'), line('context', 3, 3, 'def total():'), line('remove', 4, null, '  old'), line('add', null, 4, '  new')]);
  const {context, state, ui} = setup;
  context.document.createElementNS = (_, tag) => new Element(tag);
  context.document.activeElement = null;
  context.ResizeObserver = class { observe() {} disconnect() {} };
  context.matchMedia = () => ({matches: false});
  const code = {file_index: 0, side: 'after', lines: [2, 4], rows: ['# price', 'def total():', '  new']};
  const head = {name: 'Name', title: 'Title', summary: 'Summary'};
  state.data = {guide: {version: 2, authored: true, title: 'A cup costs 14', summary: 'Why',
    parts: [{id: 'order', name: 'Order', kind: 'same', note: 'Cups.', code: [], says: []},
      {id: 'total', name: 'Total', kind: 'changed', note: '<b>literal</b>', code: [code], says: [{text: 'The price.', code: 0, lines: [4, 4]}]},
      {id: 'fee', name: 'Fee', kind: 'new', note: 'A fee.', code: [], says: []},
      {id: 'gone', name: 'Gone', kind: 'removed', note: 'Was here.', code: [], says: []}],
    sections: [{...head, kind: 'map', boxes: ['order', 'total', 'fee', 'gone'], arrows: [arrow('order', 'total')]},
      {...head, kind: 'sequence', actors: ['Shop', 'Till'], steps: [{from: 'Shop', to: 'Till', text: 'asks', part: 'order'}, {from: 'Till', to: 'Shop', text: 'answers', part: 'total'}]},
      {...head, kind: 'cases', gates: ['order', 'total', 'fee'], cases: [{name: '2 cups', shows: '28'}, {name: '-1 cups', stops_at: 'total', shows: 'An error', note: 'No price.'}]},
      {...head, kind: 'reasons', reasons: [{part: 'fee', instead: 'No fee', source: 'guess'}], knobs: [{part: 'total', name: 'Price', value: '14'}]}],
    chapters: [{title: 'Core', summary: '', file_indices: [0]}]}};
  state.sections = [];
  ['review-tabs', 'review-pane'].forEach(id => { ui[id] = new Element(); });
  ui['review-tabs'].append(ui['tab-diff'], ui['tab-guided']);
  ui['tab-diff'].before = (...tabs) => { tabs.forEach(tab => { ui[tab.id] = tab; }); ui['review-tabs'].children.unshift(...tabs); };
  context.openLinkedGuide();
  context.renderDiff();
  const press = key => ui.diff.querySelector('[data-key="' + key + '"]').listeners.click();
  const pressed = () => ui.diff.querySelectorAll('[data-key]').filter(node => node.attributes['aria-pressed'] === 'true').map(node => node.dataset.key);
  const pane = () => ui.diff.querySelector('.guide-pane').textContent;
  return {...setup, press, pressed, pane};
}

test('a linked guide opens on its first section and keeps all code in the last tab', () => {
  const {context, state, ui, pane} = linkedPage();
  assert.equal(state.reviewView, 'section-0');
  assert.deepEqual(ui['review-tabs'].children.filter(tab => !tab.hidden).map(tab => tab.textContent), ['1. Name', '2. Name', '3. Name', '4. Name', '5. All code']);
  assert.equal(ui.diff.querySelectorAll('.file').length, 0);
  assert.equal(ui.diff.attributes['aria-labelledby'], 'tab-section-0');
  assert.match(pane(), /Total.*<b>literal<\/b>/, 'the first changed part is open, and its text is literal');
  context.onReviewTabKey({key: 'End', preventDefault() {}});
  assert.equal(state.reviewView, 'guided');
  assert.equal(ui['tab-guided'].focused, true);
  assert.equal(ui.diff.querySelectorAll('.file').length, 1);
  context.onReviewTabKey({key: 'ArrowRight', preventDefault() {}});
  assert.equal(state.reviewView, 'section-0');
  context.showFile(0);
  assert.equal(state.reviewView, 'guided', 'a changed file opens in all code');
});

test('a map shows the state before the change without its new parts', () => {
  const {ui, press, pressed, pane} = linkedPage();
  const hidden = () => ui.diff.querySelectorAll('.guide-box').filter(box => box.style.visibility === 'hidden').map(box => box.dataset.key);
  assert.deepEqual(hidden(), ['part-gone']);
  press('part-fee');
  assert.match(pane(), /A fee/);
  press('before');
  assert.deepEqual(hidden(), ['part-fee']);
  assert.ok(!pressed().includes('part-fee'));
  assert.doesNotMatch(pane(), /A fee/, 'a hidden part does not stay open');
});

test('steps, cases and reasons open the part that they name', () => {
  const {context, press, pressed, pane, ui} = linkedPage();
  context.setReviewView('section-1');
  assert.match(pane(), /^Order/);
  press('next');
  assert.match(pane(), /^Total/);
  context.setReviewView('section-2');
  assert.match(pane(), /^Fee/, 'a case that passes shows the last question');
  press('case-1');
  assert.match(pane(), /^Total/);
  assert.match(ui.diff.querySelector('.guide-result').textContent, /An error.*No price\./);
  context.setReviewView('section-3');
  assert.match(ui.diff.textContent, /guess/i);
  press('knob-0');
  assert.match(pane(), /^Total/);
  assert.deepEqual(pressed(), ['knob-0']);
  context.setReviewView('section-1');
  assert.match(pane(), /^Total/, 'a section stays where the reader left it');
});

test('a sentence lights its lines, and a snippet takes a comment on a line of the diff', () => {
  const {context, state, ui, press} = linkedPage();
  const rows = () => ui.diff.querySelectorAll('.row');
  assert.deepEqual(rows().map(row => row.dataset.row), [undefined, '1', '3']);
  press('say-0');
  assert.deepEqual(rows().map(row => row.classes.has('lit')), [false, false, true]);
  rows()[2].listeners.mousedown({button: 0, target: rows()[2]});
  assert.deepEqual(plain(context.selectionTarget()), {scope: 'line', repository: '/repo', path: 'src/example.js', side: 'new', start_line: 4, end_line: 4});
  state.threads.push({id: 1, text: 'Why 14?', target: plain(context.selectionTarget())});
  context.markThreadedRows();
  assert.equal(ui.diff.querySelectorAll('.thread-card').length, 1);
  press('say-0');
  assert.equal(ui.diff.querySelectorAll('.thread-card').length, 1, 'the comment stays when the snippet is drawn again');
  context.jumpToThread(state.threads[0]);
  assert.equal(state.reviewView, 'guided');
});

test('a guide in the old format, or none, keeps the Diff and Guided tabs', () => {
  const {context, state, ui} = guidedPage();
  context.openLinkedGuide();
  assert.equal(state.reviewView, 'diff');
  assert.deepEqual(plain(context.reviewViews()), ['diff', 'guided']);
});

const hostileLabels = ['a "quoted" [box] {x} |p| --> b9', '%%{init: {"securityLevel": "loose"}}%% click b0 "https://evil.test/x"', '**bold** `code` _x_', '1. item',
  '<img src=x onerror=alert(1)> &amp; #35;', 'one\nb9["two"]\nstyle b0 fill:red', 'direction LR here', 'end', '\\ back $$x$$ fa:fa-user', '東京 é 👩‍🍳'];

function storyPage(more = {}) {
  const setup = page([line('meta', null, null, '@@ -3,2 +3,2 @@'), line('context', 3, 3, 'def total():'), line('remove', 4, null, '  old'), line('add', null, 4, '  new')]);
  const {context, state, ui} = setup;
  const told = [];
  const frames = [];
  context.document.createElementNS = (_, tag) => new Element(tag);
  context.document.createElement = tag => {
    const node = new Element(tag);
    if (tag === 'iframe') { node.contentWindow = {postMessage: message => told.push(plain(message))}; frames.push(node); }
    return node;
  };
  context.document.activeElement = null;
  context.setTimeout = () => 0;
  state.files.push({repository: '/repo', path: 'src/menu.js', status: 'modified', added: 1, removed: 0, lines: [line('add', null, 1, 'menu')]});
  const snippet = {file_index: 0, side: 'after', lines: [2, 4], rows: ['# price', 'def total():', '  new'], text: '<b>No</b> cup, no price.', mark: [4, 4]};
  state.data = {criterion: 'The price is right', repositories: [{root: '/work/shop', paths: ['src']}], guide: {version: 3, language: 'en', authored: true,
    title: 'Orders have a price', summary: 'Ana orders 2 cups.',
    parts: [{id: 'timer', name: 'Nightly job', kind: 'missing', code: []}, {id: 'check', name: 'Above zero?', kind: 'question', code: [snippet]}, {id: 'end', name: '28', kind: 'step', code: [{...snippet, mark: undefined, text: 'The price.'}]}],
    arrows: [{from: 'timer', to: 'check'}, {from: 'check', to: 'end', text: 'yes: Ana'}],
    decide: 'Is an empty order an error?', existing: 'The menu stays the same.', existing_files: [1], existing_tests: [],
    chapters: [{title: 'Above zero?', summary: '', file_indices: [0]}, {title: 'Other changes', summary: '', file_indices: [1]}], ...more}};
  state.sections = [];
  state.story = {open: null};
  ['review-tabs', 'review-pane', 'review-title', 'repo-names'].forEach(id => { ui[id] = new Element(); });
  ui['review-tabs'].append(ui['tab-diff'], ui['tab-guided']);
  ui['tab-diff'].before = (...tabs) => { tabs.forEach(tab => { ui[tab.id] = tab; }); ui['review-tabs'].children.unshift(...tabs); };
  vm.runInContext(['const diagramFrames = new Map();', ...['diagramFrame', 'onDiagramMessage', 'reviewSummary', 'repositoryNames'].map(pageFunction), 'const NEWLINE = "\\n";'].join('\n'), context);
  context.openLinkedGuide();
  context.renderDiff();
  const says = (data, from = {}) => context.onDiagramMessage({origin: 'null', source: frames.at(-1).contentWindow, data: {type: 'senpai-diagram', ...data}, ...from});
  const loads = () => { frames.at(-1).listeners.load(); says({height: 300}); };
  const pane = () => ui.diff.querySelector('.story-code').textContent;
  return {...setup, told, frames, says, loads, pane};
}

test('a story opens on one sentence and one diagram, and names the old files that it leaves out', () => {
  const {context, state, ui, loads, told, frames, pane} = storyPage();
  assert.equal(state.reviewView, 'story');
  assert.deepEqual(ui['review-tabs'].children.filter(tab => !tab.hidden).map(tab => tab.textContent), ['Story', 'All code']);
  assert.deepEqual([ui['review-title'].textContent, ui['repo-names'].textContent], ['Diff review', 'shop']);
  loads();
  assert.deepEqual([told[0].type, told[0].diagram.kind, told[0].diagram.title], ['senpai-diagram', 'story', 'Ana orders 2 cups.']);
  assert.equal(frames[0].style.height, '300px');
  assert.equal(ui.diff.querySelectorAll('.row').length, 0, 'the code is closed at first');
  assert.equal(pane(), 'Click a box to see its code.');
  assert.match(ui.diff.textContent, /^Ana orders 2 cups\..*Your decisionIs an empty order an error\?.*Old code that also changesThe menu stays the same\.1 filesrc\/menu\.js$/);
  ui.diff.querySelector('.story-files').querySelector('button').listeners.click();
  assert.equal(state.reviewView, 'guided');
  assert.deepEqual([ui['review-title'].textContent, ui['repo-names'].textContent], ['The price is right', 'shop, only src']);
  assert.equal(ui.diff.querySelectorAll('.guide-chapter').length, 2);
});

test('a block with nothing to say is not on the story', () => {
  const {ui} = storyPage({decide: undefined, existing: undefined, existing_files: []});
  assert.equal(ui.diff.querySelectorAll('.story-foot').length, 0);
  assert.match(storyPage({existing: undefined}).ui.diff.textContent, /Old code that also changes1 file/);
  assert.match(storyPage({decide: undefined, existing: undefined, existing_files: [], existing_tests: [1]}).ui.diff.textContent, /Old code that also changes1 test filesrc\/menu\.js$/);
});

test('a click on a box shows its code, a second click hides it, and only its own frame can click', () => {
  const {ui, state, says, loads, told, pane, context} = storyPage();
  loads();
  const rows = () => ui.diff.querySelectorAll('.row');
  for (const box of ['b0', 'b9', 'check', 1, null, {id: 'b1'}, ['b1']]) {
    says({box});
    assert.equal(state.story.open, null, JSON.stringify(box));
  }
  says({box: 'b1'}, {origin: 'http://127.0.0.1'});
  says({box: 'b1'}, {source: {}});
  says({box: 'b1', type: 'other'});
  assert.equal(state.story.open, null);
  says({box: 'b1'});
  assert.match(pane(), /^<b>No<\/b> cup, no price\./, 'the text is literal');
  assert.deepEqual(rows().map(row => row.classes.has('lit')), [false, false, true]);
  assert.deepEqual(told.at(-1), {type: 'senpai-diagram-boxes', open: 'b1', asked: {}});
  rows()[2].listeners.mousedown({button: 0, target: rows()[2]});
  assert.deepEqual(plain(context.selectionTarget()), {scope: 'line', repository: '/repo', path: 'src/example.js', side: 'new', start_line: 4, end_line: 4});
  says({box: 'b2'});
  assert.match(pane(), /^The price\./);
  assert.ok(!ui.diff.querySelectorAll('.dim').length, 'without marked lines nothing is dimmed');
  says({box: 'b2'});
  assert.equal(rows().length, 0);
  assert.equal(told.at(-1).open, null);
  says({box: 'b1'});
  context.setReviewView('guided');
  context.setReviewView('story');
  assert.equal(rows().length, 3, 'the open box stays open');
});

test('a diagram that cannot be drawn leaves the boxes as buttons', () => {
  const {ui, says, loads, pane} = storyPage();
  loads();
  says({error: true});
  const buttons = ui.diff.querySelector('.story-list').querySelectorAll('button');
  assert.deepEqual(buttons.map(button => button.textContent), ['Above zero?', '28']);
  buttons[1].listeners.click();
  assert.match(pane(), /^The price\./);
});

test('the words around a story follow its language, and version 2 stays in English', () => {
  const {context, ui, says, loads, pane} = storyPage({language: 'id'});
  loads();
  assert.deepEqual(ui['review-tabs'].children.filter(tab => !tab.hidden).map(tab => tab.textContent), ['Cerita', 'Semua kode']);
  assert.equal(pane(), 'Klik kotak untuk melihat kodenya.');
  assert.match(ui.diff.textContent, /Yang perlu diputuskan.*Kode lama yang ikut berubah/);
  context.setReviewView('guided');
  assert.match(ui.diff.textContent, /Bagian 1 dari 2/);
  assert.doesNotMatch(ui.diff.textContent, /Chapter|Reviewed|Overview|Agent-authored/);
  const second = linkedPage();
  second.context.setReviewView('guided');
  assert.match(second.ui.diff.textContent, /^Overview.*Agent-authored explanation.*Chapter 1 of \d+.*Reviewed chapter/);
});

test('a story turns its diagram when the window gets narrow, and keeps the open box', () => {
  const {context, state, says, loads, told, frames, pane} = storyPage();
  loads();
  says({box: 'b2'});
  context.matchMedia = () => ({matches: true});
  context.turnStoryDiagram();
  loads();
  assert.equal(frames.length, 2);
  assert.match(told.findLast(({diagram}) => diagram).diagram.source, /^flowchart TB/);
  assert.equal(told.at(-1).open, 'b2');
  assert.match(pane(), /^The price\./);
  context.setReviewView('guided');
  context.turnStoryDiagram();
  assert.equal(frames.length, 2, 'All code has no diagram to turn');
});

test('a question about a box of a story stays at that box', async () => {
  const setup = storyPage();
  const {context, ui, take, posts, replies, press} = talkPage(setup);
  const {says, loads, told, pane, state} = setup;
  loads();
  take(talkOf([asked(1, 'answered', {about: {scope: 'part', id: 'check', name: 'Above zero?'}}), asked(2, 'waits', {about: shopLine(4)})]));
  assert.deepEqual(Object.keys(told.at(-1).asked), ['b1', 'b2'], 'a box shows that it has questions');
  assert.equal(told.at(-1).asked.b1.text, '2 ?');
  assert.doesNotMatch(pane(), /Question 1/);
  press(ui['q-head'], '2 questions');
  ui['q-list'].querySelector('tbody').children[0].listeners.click();
  assert.equal(state.story.open, 'check');
  assert.match(pane(), /Question 1Agent/);
  const count = told.length;
  context.showQuestions();
  assert.equal(told.length, count, 'the frame hears only a change');
  ui.diff.querySelector('.story-say').querySelector('.q-ask').listeners.click();
  assert.equal(ui['composer-where'].textContent, 'About: Above zero?');
  ui['composer-text'].value = 'Who is the buyer?';
  replies.push({status: 200});
  await context.askFromComposer();
  assert.deepEqual(plain(posts[0][1].about), {scope: 'part', name: 'check'});
});

test('a label of a story cannot add a box, an arrow, a link or a directive', async () => {
  const {context} = storyPage();
  for (const isDown of [false, true]) for (const label of hostileLabels) {
    const parts = [{id: 'end', name: label, kind: 'step', code: [{}]}, {id: 'x--o', name: label, kind: 'question', code: []}, {id: 'c', name: 'Later', kind: 'missing', code: []}];
    const source = context.storySource({parts, arrows: [{from: 'end', to: 'x--o', text: label}, {from: 'x--o', to: 'c'}]}, isDown);
    assert.equal(source.split('\n').length, 6, source);
    const {svg, reason} = await diagramFrame().drawing(source, 900);
    assert.equal(reason, undefined, label);
    assert.deepEqual(namesOf(svg), ['b0', 'b1', 'b2'], label);
    assert.deepEqual([...svg.matchAll(/class="node default ?([^"]*)"/g)].map(([, own]) => own), ['opens', '', 'missing'], label);
    assert.equal(svg.match(/data-ast="e:/g).length, 2, label);
    assert.equal(svg.match(/edge-pattern-dotted/g).length, 1, 'an arrow of a missing box is dotted');
    assert.doesNotMatch(svg, /<(?:script|img|image|a|foreignObject)\b|<[^>]* on\w+\s*=/i, label);
    const read = lettersOf(svg).replaceAll('&lt;', '<').replaceAll('&gt;', '>').replaceAll('&quot;', '"').replaceAll('&amp;', '&').replace(/\s/g, '');
    assert.ok(read.includes(label.replace(/\s/g, '')), `${label}: ${read}`);
    const [first, last] = [nodeAt(svg, 'b0'), nodeAt(svg, 'b2')];
    assert.ok(isDown ? first[1] < last[1] : first[0] < last[0], label);
  }
});

test('a box of a story is a button for the mouse and the keyboard, and shows when it is open', () => {
  const frame = diagramFrame();
  const listeners = {};
  Object.assign(frame.window, {addEventListener(name, run) { listeners[name] = run; }});
  Object.assign(frame, {parent: {}, location: {origin: 'http://127.0.0.1'}});
  frame.document.createElementNS = (_, tag) => new Element(tag);
  const boxes = ['b1', 'b2'].map(id => Object.assign(new Element('g'), {dataset: {id}, getBBox: () => ({x: -9, y: -5, width: 18, height: 10})}));
  boxes.forEach(box => { box.append(Object.assign(new Element('rect'), {getBBox: box.getBBox})); });
  Object.assign(frame.parts.canvas, {querySelectorAll: () => boxes, removeAttribute() {}, firstChild: new Element('svg')});
  const heard = [];
  frame.openBoxes(message => heard.push(plain(message)));
  const key = name => { let isKept = true; boxes[0].listeners.keydown({key: name, preventDefault() { isKept = false; }}); return isKept; };
  boxes[1].listeners.click();
  assert.deepEqual([key('Enter'), key(' '), key('Tab')], [false, false, true]);
  assert.deepEqual(heard, [{box: 'b2'}, {box: 'b1'}, {box: 'b1'}]);
  assert.deepEqual([boxes[0].attributes.role, boxes[0].attributes.tabindex, boxes[0].attributes['aria-expanded']], ['button', '0', 'false']);
  const tell = (data, from = {}) => listeners.message({source: frame.parent, origin: 'http://127.0.0.1', data: {type: 'senpai-diagram-boxes', ...data}, ...from});
  tell({open: 'b1', asked: {}}, {source: {}});
  tell({open: 'b1', asked: {}}, {origin: 'https://evil.test'});
  assert.equal(boxes[0].attributes['aria-expanded'], 'false');
  tell({open: 'b1', asked: {b2: {text: '?', isNew: true}}});
  assert.deepEqual(boxes.map(box => [box.attributes['aria-expanded'], box.classes.has('open'), box.querySelectorAll('.asked').length]), [['true', true, 0], ['false', false, 1]]);
  tell({open: null, asked: {}});
  assert.deepEqual(boxes.map(box => [box.attributes['aria-expanded'], box.querySelectorAll('.asked').length]), [['false', 0], ['false', 0]]);
});

const shopTask = (id, group, more = {}) => ({id, name: 'Task ' + id, group, ...more});
const shopData = {
  waiting: 1,
  items: [{id: 3, title: 'Which port?', kind: 'question', options: [], places: ['shop'], age: 130, key: 'k'}],
  agents: [{state: 'asking', agent: 'claude', project: 'shop', minutes: 2, work: {id: 'shop', title: 'Shop'}, task: {id: 2, name: 'Task 2'}},
    {state: 'working', agent: 'pi', project: 'shop', minutes: 1, work: null, task: null}],
  works: [
    {id: 'shop', title: 'Shop', state: 'active', over: false, goal: 'Sell cups',
      tasks: [shopTask(1, 'you', {note: 'Pick a price'}), shopTask(2, 'doing'), shopTask(3, 'done', {next: 'Paint the cups'})]},
    {id: 'old', title: 'Old shop', state: 'parked', over: false, tasks: [shopTask(1, 'you')]},
    {id: 'bad', error: 'work.yaml cannot be read'},
  ],
};

test('an address of the page names one place', () => {
  assert.deepEqual(pageRoute(''), {place: 'you'});
  assert.deepEqual(pageRoute('#'), {place: 'you'});
  assert.deepEqual(pageRoute('#shop'), {place: 'work', work: 'shop', task: undefined});
  assert.deepEqual(pageRoute('#shop/2'), {place: 'work', work: 'shop', task: '2'});
  assert.deepEqual(pageRoute('#shop/2/after%20100%25.md'), {place: 'work', work: 'shop', task: '2', file: 'after 100%.md'});
  assert.equal(pageRoute('#shop/2/100%.md').file, '100%.md', 'an address that a person typed');
  assert.deepEqual(pageRoute('#/you/shop/2'), {place: 'you', work: 'shop', task: '2'});
  assert.deepEqual(pageRoute('#/item/3'), {place: 'you', item: '3'});
  assert.equal(pageRoute('#/running').place, 'running');
  assert.deepEqual(pageRoute('#/documents'), {place: 'documents'});
  assert.deepEqual(pageRoute('#/folders'), {place: 'documents', folders: true});
  for (const address of ['#/documents/home/ada/50%25%20off.md', '#/documents//home/ada/50%25 off.md']) {
    assert.deepEqual(pageRoute(address), {place: 'documents', document: '/home/ada/50% off.md'});
  }
  assert.deepEqual(pageRoute('#/pulls'), {place: 'pulls'});
  assert.deepEqual(pageRoute('#/pulls/ada/shop/12'), {place: 'pulls', pull: 'ada/shop/12'});
  assert.deepEqual(pageRoute('#/pulls/ada/shop'), {place: 'pulls'});
  assert.equal(pageRoute('#/constructor').place, 'you');
});

test('one list holds the items, the asking agents and the tasks of open works', () => {
  const groups = forYou(shopData).map(group => [group.title, group.rows.map(row => [row.pick, row.sub])]);
  assert.deepEqual(groups, [
    ['An agent is waiting now', [['#/item/3', 'Question · shop'], ['#/you/shop/2', 'Needs you · shop · claude']]],
    ['Shop', [['#/you/shop/1', 'Pick a price']]],
  ]);
  assert.deepEqual(forYou({items: [], agents: [], works: []}), []);
  const due = (id, day) => shopTask(id, 'you', {due: '2026-12-' + day + 'T10:00:00Z'});
  const work = (id, ...tasks) => ({id, title: id, state: 'active', over: false, tasks});
  const works = [work('cups', due(1, 28), shopTask(2, 'you'), shopTask(3, 'answered')), work('plates', due(1, 24))];
  assert.deepEqual(forYou({...shopData, agents: [], works}).map(group => [group.title, group.rows.map(row => row.pick)]), [
    ['With a deadline', ['#/you/plates/1', '#/you/cups/1']], ['An agent is waiting now', ['#/item/3']], ['cups', ['#/you/cups/2']],
  ]);
  const [asked] = forYou({...shopData, agents: [], items: [{...shopData.items[0], places: ['/home/ada/cups', 'port 80']}]});
  assert.equal(asked.rows[0].sub, 'Question · cups · port 80');
});

test('a jump finds names first and then the text', () => {
  const to = (words, found) => jumpHits(shopData, words, found).map(hit => hit.to);
  assert.deepEqual(to('shop'), ['#shop', '#old']);
  assert.deepEqual(to('CUPS'), ['#shop', '#shop/3']);
  assert.deepEqual(to('blue', [{work: 'shop', task: 2}]), ['#shop/2']);
  assert.deepEqual(to('port'), ['#/item/3']);
  assert.equal(to('').length, 8);
  assert.deepEqual(to('document'), []);
  assert.deepEqual(jumpHits(shopData, 'document', [], true).map(hit => hit.to), ['#/documents']);
  assert.deepEqual([to('pull req'), jumpHits(shopData, 'pull req', [], false, true).map(hit => hit.to)], [[], ['#/pulls']]);
  assert.deepEqual(to('nothing like this'), []);
});

function fakeShopPage(hash, isWide = true) {
  const asked = [], opened = [];
  const page = pageOf('work.html');
  const part = (from, to) => page.slice(page.indexOf(from), page.indexOf(to));
  const nodes = ['#/item/3', '#/you/shop/1'].map(pick => ({dataset: {pick}, checkVisibility: () => true, scrollIntoView() {}}));
  const context = vm.createContext({BASE: '/', JSON, Date, pageRoute, PHONE: false, readData: url => context.fetch(url), stoppedPrograms: [], WATCH_SCAN_SECONDS: 3, SCAN_SECONDS: 30,
    location: {hash}, history: {replaceState: (_, __, address) => { context.location.hash = address === '#' ? '' : address; }},
    offline: {childNodes: ['stopped'], hidden: true, said: [], replaceChildren(...said) { this.said.push(said.join('')); }}, matchMedia: () => ({matches: isWide}),
    document: {hidden: false, body: {dataset: {}, classList: {toggle() {}}}},
    list: {dataset: {}, querySelectorAll: () => nodes, querySelector: () => null}, documents: null, finder: null, showsFolders: () => false, tellMenu() {}, stoppedQuery: () => '', wantsDocuments: true, documentsShown: 200, documentsList: () => [],
    documentAddress: path => 'documents' + path.split('/').map(encodeURIComponent).join('/'), readingOf: async () => undefined, hasOtherLinks: () => false, markedPhones: new Set(),
    fetch: address => new Promise((resolve, reject) => asked.push({address, lost: () => reject(new TypeError('lost')),
      answer: (body, status = 200) => resolve({status, text: async () => JSON.stringify(body)})})),
    showPlaces() {}, mark() {}, draw() {}, hasDraft: () => false, youList: () => [], worksList: () => [], workList: () => [], openJump: () => opened.push('jump'),
    showPrograms: () => opened.push('running'), showDetail: open => opened.push(open.item || open.task || open.place)});
  vm.runInContext(part('const route = ', 'function showProblem(') + part('async function detailOf(', 'function showDetail('), context);
  const settle = () => new Promise(resolve => setTimeout(resolve));
  return {context, asked, opened, settle, run: code => vm.runInContext(code, context),
    answerAll: async () => { while (asked.length) { asked.splice(0).forEach(({address, answer}) => answer(address.includes('works?') ? shopData : {})); await settle(); } }};
}

test('an attached Markdown file is read once, whatever the answer is, and again when a person returns to it', async () => {
  const page = rememberShown(fakeShopPage('#shop/2/the%20cups.md'));
  const refresh = async (body, status) => {
    page.context.refresh();
    page.asked.splice(0)[0].answer(shopData);
    await page.settle();
    const asked = page.asked.map(({address}) => address);
    page.asked.splice(0).forEach(({answer}) => answer(body, status));
    await page.settle();
    return asked;
  };
  const address = ['/api/works/shop/2/the%20cups.md'];
  assert.deepEqual(await refresh({error: 'no file'}, 404), address);
  assert.deepEqual(await refresh(), [], 'a refused file is not asked for every 3 seconds');
  page.run('lookAgain()');
  assert.deepEqual(await refresh({error: 'signed out'}, 401), address);
  assert.deepEqual(await refresh({text: '# Cups'}), address);
  assert.deepEqual(await refresh(), []);
  page.run('shown = {key: "#shop"}');
  assert.deepEqual(await refresh({text: '# Cups'}), address);
  page.context.location.hash = '#shop/2/after.png';
  assert.deepEqual(await refresh({files: []}), ['/api/works/shop/2'], 'another kind of file keeps its own address');
});

test('a list that was read before a change of the folders does not replace the one after it', async () => {
  const page = fakeShopPage('#/documents');
  page.run('refresh = async () => {}; readDocuments(); readDocuments(); readDocuments(true)');
  const [before, after, ...others] = page.asked;
  assert.equal(others.length, 0);
  after.answer({documents: ['after']});
  await page.settle();
  before.answer({documents: ['before']});
  await page.settle();
  assert.deepEqual(plain(page.context.documents.list), {documents: ['after']});
});

test('the list of documents is read when it opens, not again and again', async () => {
  const shelf = {folders: [{name: 'shop', path: '/home/ada/shop'}], documents: [{folder: 0, name: 'docs/a b.md', title: 'A', changed: 1}], problems: []};
  const visit = async (page, hash) => {
    page.context.location.hash = hash;
    page.context.refresh();
    const asked = [];
    while (page.asked.length) {
      page.asked.splice(0).forEach(({address, answer}) => { asked.push(address.replace(/\?.*/, '')); answer(address.includes('works') ? shopData : shelf); });
      await page.settle();
    }
    return asked.filter(address => address !== '/api/works');
  };
  const wide = rememberShown(fakeShopPage(''));
  assert.deepEqual(await visit(wide, '#/documents'), ['/api/documents']);
  assert.deepEqual(await visit(wide, '#/documents'), []);
  assert.deepEqual(await visit(wide, '#/documents/home/ada/shop/docs/a%20b.md'), ['/api/documents/home/ada/shop/docs/a%20b.md']);
  assert.deepEqual(await visit(wide, '#/documents/home/ada/shop/docs/a%20b.md'), []);
  assert.deepEqual(await visit(wide, '#shop'), []);
  let drawn;
  wide.context.documentsList = () => { drawn ??= wide.run('documents'); return []; };
  assert.deepEqual(await visit(wide, '#/documents'), ['/api/documents'], 'a person opens the list again');
  assert.equal(drawn?.list.documents.length, 1, 'the list before stays until the new one comes');
  const narrow = rememberShown(fakeShopPage('', false));
  assert.deepEqual(await visit(narrow, '#/documents/a.md'), ['/api/documents/a.md'], 'a link on a phone reads no list');
  assert.deepEqual(await visit(narrow, '#/documents'), ['/api/documents']);
});

test('one reading of the documents serves each address that a person opens meanwhile', async () => {
  const page = rememberShown(fakeShopPage('#/documents'));
  let now = 1e12;
  page.context.Date = {now: () => now};
  const lists = [];
  const look = async hash => {
    page.context.location.hash = hash;
    page.context.refresh();
    while (page.asked.some(({address}) => address !== '/api/documents')) {
      page.asked.splice(0).forEach(request => {
        if (request.address === '/api/documents') lists.push(request);
        else request.answer(request.address.includes('works') ? shopData : {text: '# A'});
      });
      await page.settle();
    }
    lists.push(...page.asked.splice(0));
  };
  await look('#/documents');
  await look('#/documents/a.md');
  now += 40000;
  page.run('lookAgain()');
  await look('#/documents/a.md');
  await look('#/running');
  await look('#/documents');
  assert.equal(lists.length, 1);
  assert.equal(page.run('isLoading'), false, 'the page goes on while the folders are read');
  lists[0].answer({folders: [], documents: [], problems: ['slow']});
  await page.settle();
  assert.deepEqual(plain(page.run('documents.list.problems')), ['slow']);
  await look('#/documents');
  assert.equal(lists.length, 1);

  await look('#shop');
  await look('#/documents');
  assert.equal(lists.length, 2);
  lists[1].lost();
  await page.settle();
  assert.equal(page.context.offline.hidden, false, 'a lost answer is said');
  await look('#/documents');
  assert.equal(lists.length, 3, 'and asked again');
});

test('an error of a file or of the list heals while a person looks at it', async () => {
  const page = rememberShown(fakeShopPage('#/documents/a.md'));
  let now = 1e12, status = 500;
  page.context.Date = {now: () => now};
  const after = async seconds => {
    now += seconds * 1000;
    page.context.refresh();
    const asked = [];
    while (page.asked.length) {
      page.asked.splice(0).forEach(({address, answer}) => {
        if (address.includes('works')) return answer(shopData);
        asked.push(address);
        answer(status === 200 ? {documents: []} : {error: 'broken config'}, status);
      });
      await page.settle();
    }
    return asked.sort();
  };
  const both = ['/api/documents', '/api/documents/a.md'];
  assert.deepEqual(await after(0), both);
  assert.deepEqual(await after(3), []);
  status = 200;
  assert.deepEqual(await after(30), both);
  assert.equal(page.run('documents.error'), '');
  assert.deepEqual(await after(60), [], 'a good answer stays');
});

test('documents are grouped by their last change, and the oldest wait behind a button', () => {
  const page = pageOf('work.html');
  const part = name => page.match(new RegExp('(function|const) ' + name + '\\b[\\s\\S]*?\\n[}\\]];?\\n'))[0];
  const context = vm.createContext({Date});
  vm.runInContext(part('DOCUMENT_GROUPS') + part('documentGroups'), context);
  const now = new Date(2026, 5, 20, 9).getTime() / 1000, day = 86400;
  const documents = [now - 60, now - 10 * 3600, now - 6 * day, now - 20 * day, now - 400 * day].map(changed => ({changed}));
  const groups = plain(context.documentGroups(documents, now)).map(([name, rows]) => [name, rows.length]);
  assert.deepEqual(groups, [['Today', 1], ['This week', 2], ['This month', 1], ['Older', 1]]);
  assert.deepEqual(plain(context.documentGroups([], now)), []);
});

test('a link to a document opens after the phone is added', () => {
  const went = [];
  const enterFrom = pathname => {
    const location = {pathname, hash: '#/documents/a.md', reload: () => went.push('reload'), replace: to => went.push(to)};
    vm.runInNewContext(pageOf('phone.html').match(/const enter = .*\n/)[0] + 'enter()', {location});
  };
  enterFrom('/');
  enterFrom('/work/');
  assert.deepEqual(went, ['reload', '/#/documents/a.md'], 'the same address with a # loads nothing');
});

test('the text before a document is not its title', () => {
  const page = pageOf('work.html');
  const context = vm.createContext({});
  vm.runInContext(page.match(/function splitProperties\([\s\S]*?\n\}/)[0], context);
  const split = text => plain(context.splitProperties(text));
  assert.deepEqual(split('---\ntags: cups\n---\n# Cups\n'), {properties: 'tags: cups', text: '# Cups\n'});
  assert.deepEqual(split('---\r\ntags: cups\r\n---\r\n# Cups'), {properties: 'tags: cups', text: '# Cups'});
  for (const text of ['# Cups\n\n---\na\n---\n', '---\n\nNo end', '']) assert.deepEqual(split(text), {properties: '', text});
});

function rememberShown(page) {
  page.context.showDetail = (open, answer, {hash}) => page.run('shown = {key: ' + JSON.stringify(hash) + '}');
  return page;
}

test('an answer for the address before the last one changes nothing', async () => {
  const page = fakeShopPage('#shop/1');
  page.context.refresh();
  const [late] = page.asked.splice(0);
  page.context.location.hash = '#shop/2';
  late.answer(shopData);
  await page.settle();
  assert.deepEqual([page.opened, page.asked], [[], []]);
  page.context.refresh();
  await page.answerAll();
  assert.deepEqual(page.opened, ['2']);
  page.context.refresh();
  page.context.location.hash = '#shop/3';
  page.context.refresh();
  await page.answerAll();
  assert.deepEqual(page.opened, ['2', '3']);
});

test('a scan that comes too late is asked again', async () => {
  const page = fakeShopPage('#/running');
  page.run('shown = {key: "#/running"}');
  page.context.refresh();
  const [works, scan] = page.asked.splice(0);
  assert.equal(scan.address, '/api/running');
  page.context.refresh();
  scan.answer({projects: []});
  works.answer(shopData);
  await page.settle();
  await page.answerAll();
  assert.deepEqual(page.opened, []);
  page.context.refresh();
  assert.ok(page.asked.some(({address}) => address === '/api/running'));
  await page.answerAll();
  assert.deepEqual(page.opened, ['running']);
});

test('only a lost answer says that the service stopped', async () => {
  const page = fakeShopPage('#shop/1');
  page.context.isTurningOn = () => true;
  const restarted = page.context.refresh();
  page.asked.splice(0)[0].lost();
  await restarted;
  assert.equal(page.context.offline.hidden, true, 'the setup for phones restarts it');
  page.context.isTurningOn = () => false;
  const lost = page.context.refresh();
  page.asked.splice(0)[0].lost();
  await lost;
  assert.equal(page.context.offline.hidden, false);
  page.context.refresh();
  await page.answerAll();
  assert.equal(page.context.offline.hidden, true);
  page.context.draw = () => { throw new TypeError('a mistake in the page'); };
  const broken = page.context.refresh();
  page.asked.splice(0)[0].answer(shopData);
  await assert.rejects(broken, /a mistake in the page/);
  assert.equal(page.context.offline.hidden, true);
});

test('the address of the jump opens it above the first item', async () => {
  const page = fakeShopPage('#/jump');
  page.context.refresh();
  await page.answerAll();
  assert.deepEqual(page.opened, ['jump', '3']);
  assert.equal(page.context.location.hash, '');
});

test('the item that is open stays open when another one comes first', async () => {
  const page = fakeShopPage('');
  page.run('shown = {key: "", pick: "#/you/shop/1"}');
  page.context.refresh();
  await page.answerAll();
  assert.deepEqual(page.opened, ['1']);
  page.run('shown = {key: "", pick: "#/item/2"}');
  page.context.refresh();
  await page.answerAll();
  assert.deepEqual(page.opened, ['1', '3']);
});

test('works that cannot be read hide no item, and the page says so once', async () => {
  const page = fakeShopPage('');
  const broken = {...shopData, works: [], agents: [], error: 'work: Permission denied'};
  for (let i = 0; i < 2; i++) {
    page.context.refresh();
    page.asked.splice(0)[0].answer(broken);
    await page.settle();
  }
  assert.deepEqual(page.opened, ['3', '3']);
  assert.equal(page.context.offline.hidden, false);
  assert.deepEqual(page.context.offline.said, ['Works, tasks or agents can be missing here: work: Permission denied']);
  page.context.refresh();
  await page.answerAll();
  assert.equal(page.context.offline.hidden, true);
});

test('a hidden page asks by the time since the last request, and says that it is hidden', () => {
  const page = fakeShopPage('');
  let now = 1000000;
  page.context.Date = class extends Date { static now() { return now; } };
  page.run(pageOf('work.html').match(/const HIDDEN_SECONDS = [\s\S]*?const isDue = .*\n/)[0]);
  const isDue = () => page.run('isDue()');
  page.context.refresh();
  assert.equal(isDue(), true, 'a visible page asks each time');
  page.context.document.hidden = true;
  assert.equal(isDue(), true, 'a page that was just hidden says so soon');
  page.context.refresh();
  assert.deepEqual(page.asked.map(({address}) => address), ['/api/works?page=visible', '/api/works?page=hidden']);
  now += 14000;
  assert.equal(isDue(), false);
  now += 1000;
  assert.equal(isDue(), true);
  page.context.refresh();
  now += 60000;
  assert.equal(isDue(), true, 'a browser that slows the timers down loses no turn');
});

test('an item that opened by itself takes no press at first', () => {
  const nodes = [{}, {}], timers = [];
  const context = vm.createContext({pageRoute, showsFolders: () => false, app: {querySelectorAll: query => query.includes('.question') ? nodes : []}, draw() {}, finish() {}, showPlace() {}, hasOtherLinks: () => false, showSought() {}, drawDiagram() {},
    setTimeout: (run, ms) => timers.push({run, ms}), clearTimeout: id => { if (timers[id - 1]) timers[id - 1].run = () => {}; }});
  const page = pageOf('work.html');
  const part = (from, to) => page.slice(page.indexOf(from), page.indexOf(to));
  vm.runInContext('let shown = {pick: "#/item/1", body: "item 1"};' + part('const isPicked = ', 'function opened(') + part('function showDetail(', 'let isFirst = '), context);
  const show = (hash, item, moved, body = 'item ' + item) => context.showDetail({place: 'you', item}, {body, parts: () => []}, {hash, moved});
  const isHeld = () => nodes.map(node => Boolean(node.inert));
  show('', '2', true);
  assert.deepEqual(isHeld(), [true, true], 'the next item after an answer');
  assert.ok(timers.at(-1).ms >= 600);
  show('#/item/2', '2', true);
  assert.deepEqual(isHeld(), [false, false], 'a person opened it');
  show('#/item/3', '3', true);
  assert.deepEqual(isHeld(), [false, false], 'a person opened another one');
  show('', '4', true);
  show('', '5', false);
  timers[0].run();
  timers[1].run();
  assert.deepEqual(isHeld(), [true, true], 'the item before was withdrawn, and its timer frees nothing');
  timers.at(-1).run();
  assert.deepEqual(isHeld(), [false, false]);
  show('', '5', false);
  assert.deepEqual(isHeld(), [false, false], 'an update of the same item');
  show('#/item/5', '5', true);
  show('#/item/5', '5', false, 'item 5 of a new service');
  assert.deepEqual(isHeld(), [true, true], 'another question with the same number');
});

test('a review reports itself only while its rail has room', async () => {
  const page = pageOf('review-page.html');
  const code = page.slice(page.indexOf('const RAIL_SECONDS = '), page.indexOf('el("approve").addEventListener("click", '));
  const run = hasRoom => {
    const asked = [], on = {};
    const listen = target => ({addEventListener: (name, act) => { on[target + ' ' + name] = act; }});
    const room = {matches: hasRoom, ...listen('room')};
    const document = {hidden: false, ...listen('document')};
    const context = vm.createContext({rail: {}, boot: {}, HOME: '/', PHONE: false, readData: url => context.fetch(url), keyHeader: () => ({}), matchMedia: () => room, document,
      fetch: async address => { asked.push(address); return {ok: false}; },
      setTimeout: act => act(), setInterval: (act, ms) => { on.tick = act; on.every = ms; }});
    vm.runInContext(code, context);
    return {asked, on, room, document, leave: context.leaveRail};
  };
  const narrow = run(false);
  narrow.on.tick();
  narrow.on['document visibilitychange']();
  narrow.leave();
  assert.deepEqual(narrow.asked, []);
  const wide = run(true);
  assert.equal(wide.on.every, 60000);
  wide.on.tick();
  wide.document.hidden = true;
  wide.on['document visibilitychange']();
  assert.deepEqual(wide.asked.splice(0), ['/api/works?page=review', '/api/works?page=review', '/api/works?page=hidden']);
  wide.room.matches = false;
  wide.on['room change']();
  wide.on.tick();
  wide.leave();
  assert.deepEqual(wide.asked, ['/api/closed']);
});

test('the phones have a place of their own only when phones are set up', () => {
  assert.deepEqual(pageRoute('#/phones'), {place: 'phones'});
  const to = data => jumpHits(data, 'phones').map(hit => hit.to);
  assert.deepEqual(to(shopData), []);
  assert.deepEqual(to({...shopData, phones: {added: []}}), ['#/phones']);
});

const vendor = name => require('node:zlib').gunzipSync(fs.readFileSync(path.join(__dirname, '../assets/vendor', name + '.gz')));
const vendorModule = name => {
  const module = {exports: {}};
  new Function('module', 'exports', vendor(name).toString())(module, module.exports);
  return module.exports;
};

function diagramFrame({dark = true} = {}) {
  const parts = {};
  const part = id => parts[id] ||= {id, hidden: id === 'trace', options: [], selectedIndex: 0, run: {}, classList: {toggle() {}},
    add(option) { this.options.push(option); }, addEventListener(name, run) { this.run[name] = run; }};
  const window = {addEventListener() {}};
  const context = vm.createContext({window, parts, TextEncoder, setTimeout, clearTimeout, setInterval, clearInterval,
    Option: function (text) { this.text = text; }, document: {getElementById: part, body: {}},
    getComputedStyle: () => ({backgroundColor: dark ? 'rgb(25, 28, 33)' : 'rgb(255, 255, 255)'}),
    matchMedia: query => ({matches: query.includes('dark') && dark, addEventListener() {}})});
  vm.runInContext(vendor('mermaid.min.js').toString(), context);
  vm.runInContext(pageOf('guide-diagram.html').match(/<script nonce="__SENPAI_DIAGRAM_NONCE__">([\s\S]*?)<\/script>/)[1], context);
  return context;
}
const lettersOf = svg => svg.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');
const namesOf = svg => [...svg.matchAll(/class="node[^"]*"[^>]* data-id="([^"]+)"/g)].map(([, id]) => id);
const nodeAt = (svg, id) => svg.match(new RegExp(`class="node[^"]*" data-id="${id}"[^>]*translate\\(([-\\d.]+),([-\\d.]+)\\)`)).slice(1).map(Number);

test('each vendored file is the file that PROVENANCE names', () => {
  const rows = [...pageOf('PROVENANCE.md').matchAll(/^\| `([^`]+)` \| `([0-9a-f]{64})` \|$/gm)];
  assert.equal(rows.length, 10);
  for (const [, name, hash] of rows) {
    const file = name.startsWith('vendor/') ? vendor(name.slice('vendor/'.length)) : fs.readFileSync(path.join(__dirname, '../assets', name));
    assert.equal(require('node:crypto').createHash('sha256').update(file).digest('hex'), hash, name);
  }
  assert.ok(rows.some(([, , hash]) => hash === 'bf855332d909c8a5ec994c173e012110dea009ff1fc5d562cd736a76d4971bc5'), 'Mermaid 13.0.0');
});

test('a label can name a direction, and a line that cannot be drawn whole is not drawn', async () => {
  const {drawing} = diagramFrame();
  for (const source of [
    'flowchart TD\n  a["shelf direction LR here"] --> b["cup"]\n  b --> c[last]',
    'flowchart TD\n  a -->|direction TB| b[cup, not direction LRX] --> c[last]\n  c -- redirection TDs --> d[shelf]',
    'flowchart TD\n  a["pick a direction\n  LR or not"] --> b[shelf cup] --> c[last]',
    'stateDiagram-v2\n  a --> b: shelf direction LR cup\n  b --> last',
    'classDiagram\n  a --> last : shelf direction LR cup',
    'erDiagram\n  a ||--o{ last : "shelf direction LR cup"',
    'erDiagram\n  a ||--o{ last : "shelf Direction LR cup DIRECTION TB"',
    'flowchart TD\n  accTitleBox["shelf direction LR cup"] --> last',
    'flowchart TD\n  a["shelf\n  direction LR\n  cup"] --> last',
    'sankey-beta\nshelf cup,direction LR,10\nshelf cup,last,5',
  ]) {
    const text = lettersOf((await drawing(source, 900)).svg);
    for (const word of ['direction', 'shelf', 'cup', 'last']) assert.ok(text.toLowerCase().includes(word), `${word} in ${source}: ${text}`);
    assert.ok(!text.includes('#'), text);
  }
  const {svg} = await drawing('flowchart TD\n  subgraph s [Shop]\n    direction LR\n    a --> b\n  end', 900);
  assert.equal(nodeAt(svg, 'a')[1], nodeAt(svg, 'b')[1], 'a real direction still turns its group');
  for (const source of [
    'flowchart TD\n  a --> b; direction LR',
    'flowchart TD\n  a --> direction\n  TB --> c',
    'flowchart TD\n  direction LR # left to right\n  a --> b',
    'stateDiagram-v2\n  state s { direction LR }\n  a --> b',
    'stateDiagram-v2\n  a --> b; direction LR',
    'stateDiagram-v2\n  direction TB; x --> y',
    'stateDiagram-v2\n  DIRECTION TB; x --> y',
    'erDiagram\n  a ||--o{ b : has direction LR',
    'stateDiagram-v2\n  direction TD\n  a --> b',
    'stateDiagram-v2\n  state s {\n    direction TD\n    a --> b\n  }',
    'erDiagram\n  direction TD\n  a ||--o{ b : x',
    'erDiagram\n  direction LR # left to right\n  a ||--o{ b : x',
  ]) {
    assert.match((await drawing(source, 900)).reason ?? 'drawn', /direction LR.*line of its own/, source);
  }
  for (const end of ['', ';', ' %% left to right', ' # left to right', '#left', '; # left']) {
    const {svg} = await drawing(`stateDiagram-v2\n  direction LR${end}\n  a --> b`, 900);
    assert.equal(nodeAt(svg, 'a')[1], nodeAt(svg, 'b')[1], end);
    assert.deepEqual(namesOf(svg), ['a', 'b'], end);
  }
  const {svg: told} = await drawing('---\ntitle: shelf direction LR\n---\nflowchart TD\n  accTitle: cup direction LR\n  accDescr {\n    last direction TB\n  }\n  a --> b', 900);
  for (const text of ['shelf direction LR', 'cup direction LR', 'last direction TB']) assert.ok(told.includes(text), text);
  assert.ok(!told.includes('#110;'), 'no code in the text for a screen reader');
  await assert.rejects(drawing('flowchart TD\n  a["direction LR"] --> b[', 900), 'another mistake is not blamed on the direction');
});

test('a diagram that is too wide runs down, and one that fits stays as written', async () => {
  const {drawing} = diagramFrame();
  const steps = count => 'flowchart LR\n' + Array.from({length: count}, (_, i) => `  s${i}[Step ${i} of the shop] --> s${i + 1}[Step ${i + 1} of the shop]`).join('\n');
  const short = await drawing(steps(2), 900);
  assert.equal(nodeAt(short.svg, 's0')[1], nodeAt(short.svg, 's2')[1]);
  for (const [count, width] of [[2, 320], [9, 900]]) {
    const turned = await drawing(steps(count), width);
    assert.ok(nodeAt(turned.svg, 's0')[1] < nodeAt(turned.svg, 's2')[1], `${count} steps at ${width}`);
    assert.ok(turned.width <= width);
  }
});

test('a box is blue, the group around it is neutral, and bold has no asterisks', async () => {
  for (const [dark, box, group] of [[true, '#203558', '#15181c'], [false, '#e4edfc', '#fbfbfc']]) {
    const {svg} = await diagramFrame({dark}).drawing('flowchart LR\n  subgraph s [Shop]\n    a["one **blue** cup"]\n  end\n  subgraph t [Stock]\n    b\n  end\n  a -->|asks| b', 900);
    assert.ok(svg.includes(`primaryColor,${box}`), svg.slice(0, 900));
    assert.ok(svg.includes(`clusterBkg,${group}`), svg.slice(0, 900));
    assert.ok(lettersOf(svg).includes('blue') && !svg.includes('**'));
  }
  const {svg} = await diagramFrame().drawing('flowchart LR\n  a["**all** of src/*.ts and lib/*.ts"] --> b["__init__.py"]', 900);
  for (const text of ['src/*.ts', 'lib/*.ts', '__init__.py']) assert.ok(lettersOf(svg).includes(text), text);
  for (const text of ['f(**kwargs, **opts)', '2**8 and 3**2', 'a ** b ** c', 'f(**a) + g(**b)', 'src/**/a/**/b', 'skip **/node_modules/** here', 'match **/dist/** and **/build/**']) {
    assert.ok(lettersOf((await diagramFrame().drawing(`flowchart LR\n  a["${text}"] --> b`, 900)).svg).includes(text), text);
  }
  const marked = await diagramFrame().drawing('flowchart LR\n  a["**Buy**, then (**pay**)"] --> b', 900);
  assert.ok(!marked.svg.includes('**'), 'bold beside a comma or in brackets');
});

test('a hostile diagram gets no script, link, image or remote style into the drawing', async () => {
  const {drawing} = diagramFrame();
  for (const source of [
    'flowchart LR\n  a["<img src=x onerror=alert(1)><script>alert(1)</script>"] --> b',
    'flowchart LR\n  a --> b\n  click a "javascript:alert(1)"\n  click b "https://evil.test/x"',
    'flowchart LR\n  a@{ img: "https://evil.test/a.png", label: "cup", h: 60 } --> b',
    'flowchart LR\n  a --> b\n  classDef z fill:url(https://evil.test/a.png)\n  class a z',
    'flowchart LR\n  a --> b\n  style a fill:red" onclick="alert(1)',
    '%%{init: {"securityLevel": "loose", "themeCSS": "*{background:url(https://evil.test/c)}", "fontFamily": "x;background:url(https://evil.test/d)"}}%%\nflowchart LR\n  a --> b\n  click b "https://evil.test/x"',
  ]) {
    const {svg} = await drawing(source, 900).catch(() => ({svg: ''}));
    assert.doesNotMatch(svg, /<(?:script|img|image|a|foreignObject)\b|<[^>]* on\w+\s*=|<[^>]*(?:javascript:|evil\.test)/i, source);
  }
  await assert.rejects(drawing('flowchart LR\n' + '  a --> b\n'.repeat(81), 900, false), /81|80/);
  await assert.rejects(drawing('flowchart LR\n' + '  a --> b\n'.repeat(501), 900, true), /501|500/);
  for (const [head, line] of [['sequenceDiagram', 'a->>b: x'], ['stateDiagram-v2', 'a --> b'], ['erDiagram', 'a ||--o{ b : x'], ['classDiagram', 'a --> b']]) {
    assert.ok((await drawing(`${head}\n` + `  ${line}\n`.repeat(100), 900, false)).svg, `100 lines of ${head} in a guide`);
  }
});

test('a path is traced step by step over the nodes that Mermaid drew', async () => {
  const frame = diagramFrame();
  const {svg} = await frame.drawing('flowchart LR\n  pick["Pick a cup of the shop that is still there"] --> pay{Pay}\n  pay -->|no| stop[Do **not** save the row]\n  pay --> send', 900);
  const spansOf = text => [...text.matchAll(/<tspan([^>]*)>([^<]*)<\/tspan>/g)].map(([, attributes, textContent]) =>
    ({textContent, hasAttribute: name => attributes.includes(` ${name}=`)}));
  const found = pattern => [...svg.matchAll(pattern)].map(([, id, text = '']) => ({id, classes: new Set(),
    dataset: {id, ast: id}, textContent: lettersOf(text), querySelectorAll: query => spansOf(text).filter(span => query === 'tspan' || span.hasAttribute('x')),
    getBoundingClientRect: () => ({left: 0, right: 9}), classList: {toggle(name, on) { on ? this.owner.classes.add(name) : this.owner.classes.delete(name); }}}));
  const nodes = found(/class="node[^"]*" data-id="([^"]+)"[^>]*>([\s\S]*?)<\/g>/g);
  const edges = found(/data-ast="(e:[^"]+)"/g).map(edge => ({dataset: {ast: edge.id.replace('&gt;', '>')}}));
  for (const node of nodes) node.classList.owner = node;
  Object.assign(frame.parts.canvas, {querySelectorAll: query => query.startsWith('.node') ? nodes : edges, getBoundingClientRect: () => ({left: 0, right: 900})});
  frame.controls([{label: 'Refused', nodes: ['pick', 'pay', 'stop']}, {label: 'No such arrow', nodes: ['pick', 'send']}, {label: 'No such box', nodes: ['pick', 'gone']}]);
  const {trace, path, step} = frame.parts;
  assert.equal(trace.hidden, false);
  assert.deepEqual(path.options.map(({text}) => text), ['Refused']);
  step.run.click();
  assert.equal(frame.parts.status.textContent, '1 / 3 · Pick a cup of the shop that is still there');
  step.run.click();
  step.run.click();
  assert.equal(frame.parts.status.textContent, '3 / 3 · Do not save the row');
  assert.deepEqual(nodes.map(({id, classes}) => [id, ...classes]), [['pick', 'trace-visited'], ['pay', 'trace-visited'], ['stop', 'trace-current'], ['send']]);
});

function listPage(more = {}) {
  const element = tag => ({tag, children: [], dataset: {}, className: '', title: '', attributes: {}, style: {}, listeners: {}, value: '',
    append(...children) { this.children.push(...children); }, prepend(...children) { this.children.unshift(...children); },
    replaceChildren(...children) { this.children = children; }, addEventListener(name, listener) { this.listeners[name] = listener; }, focus() {},
    setAttribute(name, value) { this.attributes[name] = value; }});
  const context = vm.createContext({BASE: '/', PHONE: false, LOGOS: {}, Date, location: {hash: '#shop/1'}, HOLD_MS: 700, listed: words => words.join(' and '), ...more,
    document: {createElement: element, createElementNS: (_, tag) => element(tag), getElementById: () => element('div')}});
  const page = pageOf('work.html');
  const part = (from, to) => page.slice(page.indexOf(from), page.indexOf(to));
  vm.runInContext(pageOf('rail.js') + pageOf('work-state.js') + part('const GROUPS = [', 'const questions = new Map')
    + page.match(/function date\([\s\S]*?\n\}/)[0] + 'const capital = text => text;' + page.match(/function age\([\s\S]*?\n\}/)[0] + page.match(/function changedAgo\([\s\S]*?\n\}/)[0]
    + ['function count(', 'function button(', 'function headCell('].map(name => page.slice(page.indexOf(name)).match(/^[\s\S]*?\n\}/)[0]).join('\n') + '\n'
    + part('const DAY_SECONDS = ', 'let phonesAnswer') + part('function outside(', 'const LOGO_OF') + part('function otherFileView(', 'function toast(') + part('const isMarkdown = ', 'const isStale') + part('const pageOfFile = ', '// Notes can start')
    + part('function filesCard(', 'const route = ') + pageOf('add-phone.js') + 'const route = () => pageRoute(location.hash);', context);
  return context;
}

const textOf = node => typeof node === 'string' ? node : (node.textContent || '') + node.children.map(textOf).join('');
const all = (nodes, is) => nodes.filter(node => node && typeof node !== 'string').flatMap(node => [...(is(node) ? [node] : []), ...all(node.children, is)]);
const rowsIn = nodes => plain(all(nodes, node => node.className.split(' ').includes('it')).map(row => {
  const [name, end, sub] = row.children;
  return {name: textOf(name), full: row.title, end: textOf(end), sub: sub ? textOf(sub) : null};
}));
const titlesIn = nodes => plain(all(nodes, node => node.tag === 'h2').map(textOf));
const foldsIn = nodes => plain(all(nodes, node => node.className === 'fold').map(node => textOf(node.children[0])));

const calmWork = () => {
  const ago = minutes => new Date(Date.now() - minutes * 60000).toISOString();
  const task = (id, group, more) => shopTask(id, group, {updated: ago(120), ...more});
  return {id: 'shop', title: 'Shop', state: 'active', since: null, over: false, goal: 'A buyer can pay by card', tasks: [
    task(1, 'you', {name: 'Checkout page for buyers: card, transfer and cash on delivery', note: 'Pick the price. Then tell the printer; today'}),
    task(2, 'blocked', {note: 'The bank is closed'}),
    task(3, 'doing', {next: 'Paint the cups'}),
    task(4, 'people', {waits: 'Alex'}), task(5, 'tasks', {after: {id: 3, done: false}}), task(6, 'todo'), task(7, 'later'),
    task(8, 'done'), task(9, 'done'),
  ]};
};

test('the list of a work keeps one line for each task, and folds what needs nobody', () => {
  const agents = [{state: 'working', agent: 'pi', project: 'shop', minutes: 1, work: {id: 'shop'}, task: {id: 3, name: 'Task 3'}}];
  const parts = listPage().workList(calmWork(), agents);
  assert.deepEqual(titlesIn(parts), ['Waiting for you', 'Blocked', 'In progress']);
  assert.deepEqual(foldsIn(parts), ['Waiting for others 1', 'Waiting for a task 1', 'To do 1', 'Later 1', 'Done 2', 'Agents 1']);
  const [asked, blocked, doing] = rowsIn(parts);
  assert.deepEqual(asked, {name: 'Checkout page for buyers', full: 'Checkout page for buyers: card, transfer and cash on delivery', end: '2 h', sub: 'Pick the price'});
  assert.deepEqual([blocked.end, blocked.sub], ['2 h', 'The bank is closed']);
  assert.deepEqual(doing, {name: 'Task 3', full: 'Task 3', end: '', sub: null});
});

test('the goal of a work opens from its title, and a work without tasks has no groups', () => {
  const page = listPage();
  const [about] = all(page.workList(calmWork(), []), node => node.className === 'about');
  assert.equal(about.dataset.key, 'about');
  assert.deepEqual([about.tag, about.children[0].tag, textOf(about.children[1])], ['details', 'summary', 'A buyer can pay by card']);
  const empty = listPage({BASE: '/token/work/'}).workList({id: 'new', title: 'New shop', state: 'active', over: false, tasks: []}, []);
  assert.deepEqual([titlesIn(empty), foldsIn(empty), all(empty, node => node.className === 'about').length], [[], [], 0]);
  assert.match(textOf(empty[1]), /New shop0 of 0 done/);
});

test('each state of a work has the buttons that can change it, only where the service takes them', () => {
  const page = listPage(), elsewhere = listPage({BASE: '/token/work/'});
  const doneWork = {...calmWork(), tasks: [shopTask(1, 'done'), shopTask(2, 'later')]};
  const closed = {...calmWork(), state: 'closed', over: true, outcome: 'done', closing: [{question: 'What still runs?', answer: 'Nothing'}]};
  const names = work => plain(buttonsIn(page.workList(work, [])).map(textOf));
  assert.deepEqual(names(calmWork()), ['Park', 'Finish', 'Drop']);
  assert.deepEqual(names(doneWork), ['Park', 'Drop', 'Finish']);
  assert.deepEqual(names({...doneWork, goal: null, over: true}), ['Park', 'Finish', 'Drop'], 'without a goal it is finished already');
  assert.deepEqual(names({...calmWork(), state: 'parked', note: 'Holiday'}), ['Finish', 'Drop', 'Resume']);
  assert.deepEqual(names(closed), ['Reopen']);
  assert.match(textOf(page.workList(closed, [])[1]), /What still runs\?Nothing/);
  for (const work of [calmWork(), doneWork, closed, {...calmWork(), state: 'parked'}]) assert.equal(buttonsIn(elsewhere.workList(work, [])).length, 0);
  assert.deepEqual(['parked', 'closed'].map(state => page.stateText({state, outcome: 'done', note: 'x'})), ['Parked: x', 'Finished: x']);
  assert.equal(page.stateText({state: 'closed', outcome: 'dropped', note: 'Too large'}), 'Dropped: Too large');
});

function statePage(works, answers, more = {}) {
  const page = pageOf('work.html');
  const sent = [], boxes = [], said = [], drafts = new Map();
  const context = listPage({
    works, HOLD_MS: 0, setTimeout: () => 0, shown: {},
    ask: async () => ({status: 500, body: '{}'}), refresh: async () => more.meanwhile?.(works),
    send: async (action, body) => { sent.push(plain(body)); return answers.shift(); }, toast: text => said.push(text),
    sessionStorage: {getItem: key => drafts.get(key) ?? null, setItem: (key, text) => drafts.set(key, text), removeItem: key => drafts.delete(key)}, ...more.context});
  vm.runInContext(page.match(/function programName\([\s\S]*?\n\}/)[0] + page.match(/const listed = .*\n/)[0], context);
  const make = context.document.createElement;
  vm.runInContext('list.querySelectorAll = () => []; list.querySelector = () => null', context);
  context.document.body = {append: box => boxes.push(box)};
  context.document.createElement = tag => {
    const node = make(tag);
    if (tag === 'dialog') Object.assign(node, {open: false, showModal() { node.open = true; }, close() { node.open = false; node.listeners.close(); }, remove() { boxes.splice(boxes.indexOf(node), 1); }});
    return node;
  };
  const inBox = is => all(boxes[0]?.children || [], is);
  return {context, sent, said, drafts, boxes, inBox,
    title: () => inBox(node => node.id === 'state-title').map(textOf)[0],
    text: () => (boxes[0]?.children || []).map(textOf).join('|'),
    named: name => inBox(node => node.tag === 'button' && (node.attributes['aria-label'] || node.textContent || textOf(node)) === name)[0],
    async press(name) { const node = this.named(name); assert.ok(node && !node.disabled, name + ' in ' + this.text()); await node.listeners.click(); },
    write(text, at = 0) { const node = inBox(node => node.tag === 'textarea')[at]; node.value = text; node.listeners.input(); }};
}

const inShop = more => ({works: [calmWork(), {...calmWork(), id: 'gifts', title: 'Gifts', state: 'parked', since: 40, note: 'Holiday'}, {...calmWork(), id: 'stock', title: 'Stock'}], agents: [], items: [], ...more});

test('the page promises that senpai tells an agent to stop only when it can', () => {
  const agent = more => ({state: 'working', agent: 'Pi', project: 'shop', minutes: 1, work: {id: 'shop'}, task: {id: 3, name: 'Send mail'}, told: null, can_be_told: false, ...more});
  const inBox = agents => {
    const page = statePage(inShop({agents}), []);
    page.context.stateBox('shop', 'parked').turnTo('parked');
    return plain(page.inBox(node => node.tag === 'li').map(textOf)).filter(text => text.startsWith('Pi'));
  };
  assert.deepEqual(inBox([agent(), agent({can_be_told: true}), agent({state: 'done'}), agent({minutes: 3000})]),
    ['Pi works on itTell it to stop', 'Pi works on itsenpai tells it to stop', 'Pi has it openTell it to stop']);
  const parked = {...calmWork(), state: 'parked', note: 'Holiday'};
  const parts = listPage().workList(parked, [agent({told: true, can_be_told: true}), agent({told: false, can_be_told: true}), agent({told: false}), agent({minutes: 3000})]);
  assert.equal(titlesIn(parts)[0], 'An agent still has it open');
  assert.deepEqual(rowsIn(parts).slice(0, 3).map(row => row.sub), ['Told to stop · shop · Pi', 'Not told yet · shop · Pi', 'Tell it to stop · shop · Pi'].map(text => 'P' + text));
  assert.ok(foldsIn(parts).includes('Agents quiet for a day or more 1'));
});

test('a park needs a reason, and a page that got no answer keeps the words', async () => {
  const problem = 'The senpai service did not answer, so this is maybe not done.';
  const page = statePage(inShop(), [{problem}, {}]);
  page.context.stateBox('shop', 'parked').turnTo('parked');
  assert.equal(page.title(), 'Park Shop?');
  assert.equal(page.named('Park').disabled, true);
  page.write('   ');
  assert.equal(page.named('Park').disabled, true, 'spaces are no reason');
  await page.press('Waits for somebody');
  page.write(' the\tbank ');
  await page.press('Park');
  assert.match(page.text(), /maybe not done/);
  assert.deepEqual([page.boxes.length, page.said], [1, []]);
  await page.press('Cancel');
  page.context.stateBox('shop', 'parked').turnTo('parked');
  assert.equal(page.inBox(node => node.tag === 'textarea')[0].value, ' the\tbank ');
  await page.press('Park');
  const body = {work: 'shop', from: 'active', since: null, to: 'parked', note: 'Waits for somebody: the bank'};
  assert.deepEqual(page.sent, [body, body]);
  assert.deepEqual([page.boxes.length, page.said, page.drafts.size], [0, ['Shop is parked.'], 0]);
});

test('a change that fails after its box is closed is still told', async () => {
  const page = statePage(inShop(), [{problem: 'Nothing is changed. The disk is full.', status: 500}]);
  page.context.stateBox('shop', 'parked').turnTo('parked');
  await page.press('Now and then');
  const sending = page.press('Park');
  page.boxes[0].close();
  await sending;
  assert.deepEqual([page.boxes.length, page.said, page.drafts.size], [0, ['Nothing is changed. The disk is full.'], 1]);
});

test('a reason has room for 200 characters, with the picked one', () => {
  const page = statePage(inShop(), []);
  page.context.stateBox('shop', 'parked').turnTo('parked');
  page.write('é'.repeat(200));
  assert.equal(page.named('Park').disabled, false);
  page.write('é'.repeat(203));
  assert.match(page.text(), /Keep it to 200 characters\. This is 3 too long/);
  assert.equal(page.named('Park').disabled, true);
});

test('a work with open tasks or an unread answer cannot finish, and says the way out', async () => {
  const data = inShop();
  const page = statePage(data, []);
  page.context.stateBox('shop', 'done').turnTo('done');
  assert.equal(page.title(), 'Shop is not finished yet');
  assert.match(page.text(), /6 tasks are still open/);
  assert.deepEqual(plain(page.inBox(node => node.tag === 'a').map(node => node.href)), [1, 2, 3, 4, 5, 6].map(id => '#shop/' + id));
  await page.press('Drop it');
  assert.equal(page.title(), 'Drop Shop?');
  await page.press('Cancel');
  data.works[0].tasks = [shopTask(1, 'answered', {status: 'doing', group: 'done', answer: {at: new Date().toISOString(), read: null}})];
  for (const to of ['done', 'dropped']) {
    page.context.stateBox('shop', to).turnTo(to);
    assert.equal(page.title(), 'No agent has read your answer yet', to);
    assert.match(page.text(), /Continue task 1 of shop in senpai/);
    if (to === 'done') await page.press('Cancel');
  }
  await page.press('Park it');
  assert.equal(page.title(), 'Park Shop?', 'a park is never held by an answer');
  assert.deepEqual(page.sent, []);
});

test('a finish asks nothing, and a task that opens meanwhile stops it with the reason', async () => {
  const data = inShop();
  data.works[0].tasks = [shopTask(1, 'done')];
  const page = statePage(data, [{problem: 'x', reason: 'open'}], {meanwhile: data => { data.works[0].tasks.push(shopTask(2, 'todo')); }});
  page.context.stateBox('shop', 'done').turnTo('done');
  assert.deepEqual(page.inBox(node => node.tag === 'textarea'), []);
  await page.press('Finish');
  assert.deepEqual(page.sent, [{work: 'shop', from: 'active', since: null, to: 'done', note: ''}]);
  assert.equal(page.title(), 'Shop is not finished yet');
  assert.match(page.text(), /A task opened in the meantime, so nothing is changed\./);
  assert.deepEqual(page.said, []);
});

test('a work that another one parked or closed meanwhile is not said to be done', async () => {
  const page = statePage(inShop(), [{problem: 'Shop changed in the meantime and is closed now, so nothing is changed.', reason: 'moved'}],
    {meanwhile: data => { data.works[0].state = 'closed'; }});
  page.context.stateBox('shop', 'parked').turnTo('parked');
  await page.press('Now and then');
  await page.press('Park');
  assert.deepEqual([page.boxes.length, page.said], [0, ['Shop changed in the meantime and is closed now, so nothing is changed.']]);
});

test('a resume asks nothing, also beside other active works, and tells a refusal', async () => {
  const data = inShop();
  const page = statePage(data, [{}, {problem: 'Gifts changed in the meantime.', reason: 'moved'}]);
  await page.context.resume(data.works[1], {});
  await page.context.resume(data.works[1], {});
  const body = {work: 'gifts', from: 'parked', since: 40, to: 'active'};
  assert.deepEqual(page.sent, [body, body]);
  assert.deepEqual([page.boxes.length, page.said], [0, ['Gifts is active again.', 'Gifts changed in the meantime.']]);
});

test('a file on a phone opens inside senpai', () => {
  const files = [{name: 'look.html', url: '/f/look.html', image: false, shown: true}, {name: 'after.png', url: '/f/after.png', image: true, shown: true},
    {name: 'cups.zip', url: '/f/cups.zip', image: false, shown: false}, {name: 'plan.md', url: '/f/plan.md', image: false, shown: true}];
  const task = {id: 1, name: 'Look', work: {id: 'shop', title: 'Shop'}, files};
  const linksOf = page => all([page.filesCard(task)], node => node.tag === 'a').map(node => [node.href, node.target]);
  const phone = listPage({PHONE: true});
  assert.deepEqual(plain(linksOf(phone)), ['look.html', 'cups.zip', 'plan.md', 'after.png'].map(name => ['#shop/1/' + name, null]));
  assert.deepEqual(plain(linksOf(listPage())), [['/f/look.html', '_blank'], ['/f/cups.zip', '_blank'], ['#shop/1/plan.md', null], ['/f/after.png', '_blank']]);
  const shown = name => plain(all(phone.otherFileView(task, name), node => ['iframe', 'img', 'a'].includes(node.tag)).map(node => [node.tag, node.src || node.href, node.attributes.sandbox]));
  const links = [['a', '#shop/1', null], ['a', '#shop/1', null]];
  assert.deepEqual(shown('look.html'), [...links, ['iframe', '/f/look.html', 'allow-scripts']]);
  assert.deepEqual(shown('after.png'), [...links, ['img', '/f/after.png', null]]);
  assert.deepEqual(shown('cups.zip'), links);
  assert.match(textOf(phone.otherFileView(task, 'cups.zip')[1]), /on your computer/);
});

test('each phone in the list can open senpai', () => {
  const row = name => ({name, here: false, added: '2026-01-02T00:00:00Z', used: null, device: null});
  const shown = phones => textOf(listPage().phonesView({phones, set_up: true, looking: false, problem: null})[1]);
  assert.match(shown([row('Pocket phone'), row('Old tablet')]), /^2 phones can open senpai/);
  assert.match(shown([]), /^No phone can open senpai/);
});

test('the card for a new phone follows the service, and says when it ended', () => {
  const page = listPage({qrCode: () => [[true]]});
  const data = card => ({phones: [{name: 'iPhone'}], address: 'https://desk.example.ts.net/', card});
  const show = card => {
    page.followCard(data(card), false);
    return page.addPhoneCard(data(card));
  };
  const ask = (id, number, more = {}) => ({id, number, own: true, login: 'ada@example.com', device: {kind: 'iPhone', name: 'demo-phone', model: null}, ...more});
  assert.equal(show(null), null);
  assert.equal(textOf(page.addPhoneButton()), 'Add a phone');
  const code = textOf(show({asks: [], online: []}));
  assert.match(code, /Point the camera.*desk\.example\.ts\.net.*No phone is online/);
  assert.equal(page.addPhoneButton(), null);
  assert.match(textOf(show({asks: [], online: ['a', 'b', 'c']})), /3 phones are online/);
  assert.doesNotMatch(textOf(show({asks: [], online: null})), /online/, 'nothing is known yet');
  const one = show({asks: [ask('x', 47)], online: null});
  assert.match(textOf(one), /Does your phone show 47\?iPhone · demo-phone · your Tailscale account/);
  assert.equal(all([one], node => node.tag === 'input')[0].value, 'iPhone 2', 'a name that no other phone has');
  const two = show({asks: [ask('x', 47), ask('y', 83, {own: false, login: 'sam@example.com'})], online: null});
  assert.match(textOf(two), /Which number.*83iPhone · demo-phoneAnother Tailscale account: sam@example\.com/);
  assert.match(textOf(show(null)), /^senpai stopped waiting/);
  page.followCard(data(null), true);
  assert.equal(page.addPhoneCard(data(null)), null, 'gone after a visit to another page');
});

test('the cards for a new phone have the class names of their style', () => {
  const used = new Set([...pageOf('add-phone.js').matchAll(/"([^"\n]*)"/g)].flatMap(([, text]) => text.trim().split(' ')));
  const styled = [...pageOf('add-phone.css').matchAll(/\.([a-z][a-z-]*)/g)].map(([, name]) => name);
  assert.deepEqual([...new Set(styled)].filter(name => !used.has(name)), ['top']);
});

test('a card says what stops the address for phones, and what to do', () => {
  const page = listPage({qrCode: () => [[true]], setTimeout: run => page.waiting.push(run)});
  page.waiting = [];
  const show = setup => {
    vm.runInContext('Object.assign(newPhone, {stage: "setup", setup: ' + JSON.stringify(setup) + '})', page);
    const card = page.addPhoneCard({phones: [], card: null});
    return [textOf(card), plain(all([card], node => ['button', 'a'].includes(node.tag)).map(node => textOf(node)))];
  };
  assert.deepEqual(show({trouble: 'missing'})[1], ['Get Tailscale', 'Check again', 'Cancel']);
  assert.deepEqual(show({trouble: 'off'})[1], ['Check again', 'Cancel']);
  assert.deepEqual(show({trouble: 'port', port: 443, free: 8443}), ['Another page has the usual port, 443senpai leaves it alone and can use port 8443.Use port 8443Cancel', ['Use port 8443', 'Cancel']]);
  assert.deepEqual(show({trouble: 'port', port: 8443, free: null})[1], ['Check again', 'Cancel']);
  assert.match(show({trouble: 'busy', count: 1})[0], /^1 thing waits for you.*Decide this first/);
  assert.match(show({trouble: 'busy', count: 2})[0], /^2 things wait for you.*Decide these first/);
  const [text, buttons] = show({state: 'off', address: 'https://desk.example.ts.net:8443/'});
  assert.match(text, /desk\.example\.ts\.net:8443Only devices.*public list/);
  assert.deepEqual(buttons, ['Turn on', 'Cancel']);
  const turning = setup => {
    vm.runInContext('newPhone.stage = "turning"', page);
    page.followCard({phones: [], card: null, setup}, false);
    return textOf(page.addPhoneCard({phones: [], card: null}));
  };
  assert.match(turning(null), /^Turning on/);
  assert.equal(page.waiting.length, 0);
  assert.match(turning({done: false, error: 'the port is used'}), /cannot give.*the port is used/);
  turning({done: true, error: null});
  assert.equal(page.waiting.length, 1, 'it opens the card by itself');
});

test('for you is one line for each task, and agents that need nobody are folded', () => {
  const work = calmWork();
  const data = {...shopData, works: [work], agents: [shopData.agents[0], {...shopData.agents[1], minutes: 1}, {...shopData.agents[1], minutes: 3000}]};
  const parts = listPage().youList(data);
  assert.deepEqual(titlesIn(parts), ['An agent is waiting now', 'Shop']);
  assert.deepEqual(rowsIn(parts).slice(0, 3).map(({name, end, sub}) => [name, end, sub]), [
    ['Which port?', '2 min', 'Question · shop'], ['Task 2', '2 min', 'Needs you · shop · claude'], ['Checkout page for buyers', '2 h', null],
  ]);
  assert.deepEqual(foldsIn(parts), ['Agents 1', 'Agents quiet for a day or more 1']);
});

test('a long name shortens to its first part only when that part tells it apart', () => {
  const long = ' and then the rest of a long name that does not fit';
  const short = (name, others = []) => shortName(name, [name, ...others]);
  assert.equal(short('Short: name (kept)'), 'Short: name (kept)');
  assert.equal(short('New checkout page: list of orders' + long), 'New checkout page');
  assert.equal(short('Old shop server (update and reboot)' + long), 'Old shop server');
  assert.equal(short('fix: the basket forgets a cup' + long), 'fix: the basket forgets a cup' + long);
  assert.equal(short('The basket forgets a cup' + long), 'The basket forgets a cup' + long);
  const phone = 'Checkout page: the phone' + long;
  assert.equal(short(phone, ['Checkout page: the laptop' + long]), phone);
  assert.equal(short(phone, ['Checkout page']), phone);
});

test('the head of a task says when it changed', () => {
  const page = listPage();
  const updated = new Date(Date.now() - 21 * 3600000).toISOString();
  const task = {id: 1, name: 'Price', group: 'doing', work: {id: 'shop', title: 'Shop'}, files: [], sketch: null};
  assert.match(textOf(page.taskView({...task, updated})[1]), /Task 1 · changed 21 h ago/);
  assert.doesNotMatch(textOf(page.taskView(task)[1]), /changed/);
});

test('a deadline says how late or how near it is', () => {
  const page = listPage();
  const now = new Date();
  const at = (days, hours) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, hours).toISOString();
  const said = due => plain(page.dueParts(due));
  assert.deepEqual([said(new Date(now - 21.5 * 3600000).toISOString()).tone, said(new Date(now - 21.5 * 3600000).toISOString()).short], ['late', '21 h late']);
  assert.deepEqual([said(at(1, 9)).tone, said(at(1, 9)).short], ['near', 'Tomorrow 09:00']);
  const far = said(at(3, 5));
  assert.equal(far.tone, '');
  assert.match(far.short, /^\w{3} \d{1,2} \w{3,4} 05:00$/);
  assert.match(far.left, /^in \d+ (h|days)$/);
  const works = [{id: 'shop', title: 'Shop', state: 'active', over: false, tasks: [
    shopTask(1, 'you', {due: at(1, 9), updated: now.toISOString()}), shopTask(2, 'you', {updated: now.toISOString()}), shopTask(3, 'answered', {due: at(1, 9), updated: now.toISOString()})]}];
  const parts = page.youList({items: [], agents: [], works});
  assert.deepEqual(titlesIn(parts), ['With a deadline', 'Shop', 'Answered, not read yet']);
  assert.deepEqual(rowsIn(parts).map(row => row.end), ['Tomorrow 09:00', 'now', 'Tomorrow 09:00']);
  assert.match(textOf(parts[0]), /2 things for you/);
});

const askedTask = more => ({id: 4, name: 'Refunds', group: 'you', work: {id: 'shop', title: 'Shop'}, files: [], sketch: null, note: 'The bank closes on Monday',
  next: 'Call the bank', due: null, choices: ['Card', 'Credit'], why: 'No new screen', answer: null, question: 'words.1.a', reader: null, ...more});
const buttonsIn = nodes => all(nodes, node => node.tag === 'button' && !node.hidden);
const labelsIn = nodes => plain(buttonsIn(nodes).map(textOf));

test('a task that waits for you takes its answer on its own page', () => {
  const page = listPage();
  const parts = page.taskView(askedTask());
  assert.match(textOf(parts[2]), /The bank closes on Monday.*Recommended: Card\. No new screen/);
  assert.deepEqual(labelsIn(parts), ['Card', 'Credit', 'Send answer']);
  assert.doesNotMatch(textOf(parts[1]), /The bank|Call the bank/, 'the card says it, and the next step follows it');
  const [card, , send] = buttonsIn(parts);
  assert.equal(send.disabled, true);
  card.listeners.click();
  assert.deepEqual([card.attributes['aria-pressed'], send.disabled], ['true', false]);
  assert.deepEqual(labelsIn(listPage().taskView(askedTask({choices: ['I restarted it'], why: null}))), ['I restarted it']);
  assert.deepEqual(labelsIn(listPage().taskView(askedTask({choices: [], why: null}))), ['Send answer']);
  assert.deepEqual(labelsIn(listPage().taskView(askedTask({question: null}))), [], 'the work is closed');
});

test('the page says what happens with an answer', () => {
  const at = new Date().toISOString();
  const answered = more => askedTask({group: 'answered', answer: {option: 'Credit', text: 'Tell the buyer', at, read: null}, ...more});
  const parts = listPage().taskView(answered());
  assert.match(textOf(parts[2]), /CreditTell the buyerNo agent waits for this answer, so nothing happens yet\..*Continue task 4 of shop in senpai/);
  assert.deepEqual(labelsIn(parts), ['Copy', 'Change answer']);
  const waited = listPage().taskView(answered({reader: 'Pi'}));
  assert.match(textOf(waited[2]), /Pi waits for this and reads it now/);
  const read = listPage().taskView(answered({group: 'doing', question: null, answer: {option: null, text: 'Both', at, read: {by: 'Pi', at}}}));
  assert.match(textOf(read[2]), /BothPi read this at \d\d:\d\d and continues with it\./);
  assert.deepEqual(labelsIn(read), [], 'a read answer is corrected in the chat');
});

test('words that you typed stay when the question changes or closes', () => {
  const page = listPage();
  const fieldIn = parts => all(parts, node => node.tag === 'textarea')[0];
  const field = fieldIn(page.taskView(askedTask()));
  field.value = 'Ask the buyer';
  assert.equal(fieldIn(page.taskView(askedTask({next: 'Call them'}))), field, 'another change keeps the same field');
  const changed = page.taskView(askedTask({question: 'other.2.b', note: 'Which bank?'}));
  assert.equal(fieldIn(changed).value, 'Ask the buyer');
  assert.match(textOf(changed[2]), /changed while you were writing/);
  const closed = page.taskView(askedTask({group: 'doing', question: null}));
  assert.match(textOf(closed[2]), /was not sent.*Ask the buyer/);
  assert.deepEqual(labelsIn(closed), ['Copy', 'Discard']);
  const quiet = listPage();
  quiet.taskView(askedTask());
  assert.doesNotMatch(textOf(quiet.taskView(askedTask({question: 'words.2.b'}))[2]), /changed while/, 'nothing was typed');
});

const answerPage = reply => {
  const page = listPage({send: async () => reply, toast() {}, history: {replaceState() {}}, refresh: async () => {}, hold() {}});
  vm.runInContext('var shown = {pick: ""}', page);
  return page;
};
const pressIn = async (parts, label) => {
  buttonsIn(parts).find(node => textOf(node) === label).listeners.click();
  await new Promise(setImmediate);
};
const storageOf = kept => ({getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value), removeItem: key => kept.delete(key)});
const refusedAt = {problem: 'this task got another answer in the meantime', status: 409};

test('an answer that was refused stays on the page, also a lone choice', async () => {
  const page = answerPage(refusedAt);
  const parts = page.taskView(askedTask());
  await pressIn(parts, 'Credit');
  await pressIn(parts, 'Send answer');
  const at = new Date().toISOString();
  const read = askedTask({group: 'doing', question: null, answer: {option: 'Card', text: '', at, read: {by: 'Pi', at}}});
  const late = page.taskView(read);
  assert.match(textOf(late[2]), /was not sent.*got another answer.*Credit/);
  assert.match(textOf(late[3]), /Your answer.*Card/);
  await pressIn(late, 'Discard');
  assert.doesNotMatch(textOf(page.taskView(read)[2]), /was not sent/);
});

test('your own choice and words stay when another device answers first', async () => {
  const pressed = parts => plain(buttonsIn(parts).filter(node => node.attributes['aria-pressed'] === 'true').map(textOf));
  const answered = askedTask({group: 'answered', question: 'words.1.b', answer: {option: 'Credit', text: 'Today', at: new Date().toISOString(), read: null}});
  for (const words of ['Tell the buyer', '']) {
    const sent = [];
    const page = answerPage(refusedAt);
    page.send = async (_, body) => { sent.push(plain(body)); return {}; };
    const parts = page.taskView(askedTask());
    await pressIn(parts, 'Card');
    const field = all(parts, node => node.tag === 'textarea')[0];
    field.value = words;
    field.listeners.input();
    page.taskView(askedTask({next: 'Call them'}));
    const other = page.taskView(answered);
    assert.deepEqual(pressed(other), ['Card']);
    assert.equal(all(other, node => node.tag === 'textarea')[0].value, words);
    assert.match(textOf(other[2]), /Another answer arrived: Credit, Today\. Yours is not sent\./);
    assert.doesNotMatch(textOf(other[2]), /question changed/);
    assert.deepEqual(labelsIn(other), ['Card', 'Credit', 'Keep that answer', 'Send it anyway']);
    await pressIn(other, 'Send it anyway');
    assert.deepEqual(sent.map(({question, option, text}) => [question, option, text]), [['words.1.b', 'Card', words]]);
  }
  const page = answerPage({});
  await pressIn(page.taskView(askedTask()), 'Card');
  assert.deepEqual(pressed(page.taskView(askedTask({question: 'words.2.b'}))), [], 'a choice does not move to another question');
});

test('an answer whose reply was lost is known after a reload, also on a task with one choice', async () => {
  const at = new Date().toISOString();
  for (const label of ['I restarted it', 'Send only the note']) {
    const kept = new Map();
    const page = answerPage({problem: 'the service did not answer'});
    page.sessionStorage = storageOf(kept);
    const parts = page.taskView(askedTask({choices: ['I restarted it'], why: null}));
    const field = all(parts, node => node.tag === 'textarea')[0];
    field.value = 'The cart was empty';
    field.listeners.input();
    await pressIn(parts, label);
    const option = label === 'I restarted it' ? label : null;
    const saved = {choices: ['I restarted it'], why: null, answer: {option, text: 'The cart was empty', at, read: null}};
    for (const more of [{group: 'answered', question: 'words.1.b'}, {group: 'doing', question: null, answer: {...saved.answer, read: {by: 'Pi', at}}}]) {
      const reloaded = listPage({sessionStorage: storageOf(new Map(kept))}).taskView(askedTask({...saved, ...more}));
      assert.doesNotMatch(textOf(reloaded[2]), /not sent/, label);
      assert.match(textOf(reloaded[2]), /^Your answer, /);
    }
  }
});

test('a choice that you cleared again does not hide the answer of another device', async () => {
  const page = answerPage({});
  const parts = page.taskView(askedTask());
  await pressIn(parts, 'Card');
  page.taskView(askedTask({next: 'Call them'}));
  await pressIn(parts, 'Card');
  const at = new Date().toISOString();
  const answered = more => askedTask({group: 'answered', question: 'words.1.b', answer: {option: 'Credit', text: '', at, read: null}, ...more});
  assert.deepEqual(labelsIn(page.taskView(answered())), ['Copy', 'Change answer']);
  await pressIn(page.taskView(answered()), 'Change answer');
  assert.deepEqual(labelsIn(page.taskView(answered())), ['Card', 'Credit', 'Keep my answer', 'Send answer']);
  const newer = answered({question: 'words.1.c', answer: {option: 'Card', text: '', at, read: null}});
  assert.match(textOf(page.taskView(newer)[2]), /^Your answer, .*Card/);
});

test('an answer whose reply was lost does not fill the next question', async () => {
  const page = answerPage({problem: 'the service did not answer'});
  const parts = page.taskView(askedTask({choices: [], why: null}));
  const field = all(parts, node => node.tag === 'textarea')[0];
  field.value = 'The blue one';
  await pressIn(parts, 'Send answer');
  const read = {option: null, text: 'The blue one', at: new Date().toISOString(), read: {by: 'Pi', at: new Date().toISOString()}};
  assert.doesNotMatch(textOf(page.taskView(askedTask({group: 'doing', question: null, answer: read}))[2]), /was not sent/);
  assert.equal(all(page.taskView(askedTask({choices: [], why: null, question: 'words.2.c'})), node => node.tag === 'textarea')[0].value, '');
});

test('words for a changed question wait for a button that says so, and stay in the tab', () => {
  const sessionStorage = storageOf(new Map());
  const page = listPage({sessionStorage});
  const field = all(page.taskView(askedTask()), node => node.tag === 'textarea')[0];
  field.value = 'Ask the buyer';
  field.listeners.input();
  assert.equal(page.hasDraft('#/you/shop/4'), true, 'the task stays open while it holds words');
  const again = listPage({sessionStorage}).taskView(askedTask());
  assert.equal(all(again, node => node.tag === 'textarea')[0].value, 'Ask the buyer');
  assert.doesNotMatch(textOf(again[2]), /changed while/);
  assert.deepEqual(labelsIn(listPage({sessionStorage}).taskView(askedTask({question: 'words.2.b'}))), ['Card', 'Credit', 'Send it anyway']);
});

test('a direct link opens the group that holds its task, and a refresh leaves a closed one closed', async () => {
  const page = fakeShopPage('#shop/1');
  const group = {open: false};
  const row = {closest: () => group, scrollIntoView() {}};
  page.context.list.querySelector = () => row;
  page.context.refresh();
  await page.answerAll();
  assert.equal(group.open, true);
  group.open = false;
  page.run('shown = {key: "#shop/1"}');
  page.context.refresh();
  await page.answerAll();
  assert.equal(group.open, false);
});

test('the item that opens by itself is one that the list shows', async () => {
  const page = fakeShopPage('');
  const [folded, visible] = page.context.list.querySelectorAll();
  folded.checkVisibility = () => false;
  assert.ok(visible.checkVisibility());
  page.context.refresh();
  await page.answerAll();
  assert.deepEqual(page.opened, ['1']);
});

test('a phone without a record is not said to be unused', () => {
  const page = pageOf('work.html');
  const context = vm.createContext({});
  vm.runInContext(page.slice(page.indexOf('function usedText('), page.indexOf('const disconnecting = ')), context);
  const said = [...context.deviceTexts({name: 'Pocket phone', device: null}, {}), context.usedText(null)];
  assert.deepEqual(said, ['Not known yet', 'No use recorded yet', 'No record yet']);
});

function disconnectPage(answer, refresh) {
  const page = pageOf('work.html');
  const seen = {drawn: 0, said: []};
  const context = vm.createContext({location: {hash: '#/phones'}, shown: {key: '#/phones'}, drawnPhones: 'before', capital: text => text,
    route: () => pageRoute(context.location.hash), app: {querySelectorAll: () => [], querySelector: () => null},
    send: async () => { seen.drawn = 0; return answer; }, drawPhones: () => { seen.drawn += 1; }, toast: text => seen.said.push(text), refresh: async () => refresh(context)});
  vm.runInContext(page.slice(page.indexOf('const disconnecting = '), page.indexOf('function phoneButton(')), context);
  return {seen, press: () => context.disconnect('Pocket phone')};
}

test('a disconnect leaves the page of a problem as it is, and says that it failed', async () => {
  const signedOut = disconnectPage({problem: 'Sign in again', status: 401}, context => { context.shown = {key: null, problem: 'Sign in again'}; });
  await signedOut.press();
  assert.deepEqual(signedOut.seen, {drawn: 0, said: ['Pocket phone is not disconnected.']}, 'the page itself says why');
  const stopped = disconnectPage({problem: 'No answer'}, () => {});
  await stopped.press();
  assert.deepEqual(stopped.seen, {drawn: 1, said: []}, 'the list that stays loses its question');
  const elsewhere = disconnectPage({problem: 'No answer'}, context => { context.location.hash = '#/running'; });
  await elsewhere.press();
  assert.deepEqual(elsewhere.seen, {drawn: 0, said: ['Pocket phone may still have access. No answer']});
});

const source = (path, more) => ({folder: '/home/ada' + path.slice(1), path, only: null, from: 'config', documents: 0, places: 1, inside: null, problem: null, ...more});

function foldersPage({sources, stopped = [], unread = [], documents = 3, phones = 0, isPhone = false}) {
  const context = listPage();
  Object.assign(context, {PHONE: isPhone, HOLD_MS: 700, addEventListener() {}, works: {phones: phones ? {added: Array(phones).fill('2026-01-01T00:00:00Z')} : null}, location: {hash: '#/folders'}});
  const page = pageOf('work.html');
  const helpers = [/function button\([\s\S]*?\n\}/, /function headCell\([\s\S]*?\n\}/].map(part => page.match(part)[0]).join('\n');
  vm.runInContext(helpers + pageOf('folders.js'), context);
  vm.runInContext('documents = ' + JSON.stringify({list: {sources, stopped, unread, documents: Array(documents).fill({})}, error: ''}), context);
  return context;
}

const cellsIn = nodes => plain(all(nodes, node => node.tag === 'tr').slice(1).map(row => row.children.map(cell => textOf(cell))));

test('no two scripts of a page declare the same name', () => {
  for (const [name, count] of [['work.html', 8], ['review-page.html', 2]]) {
    const page = pageOf(name);
    const scripts = {'send.js': 'SEND', 'rail.js': 'RAIL', 'find.js': 'FIND', 'folders.js': 'FOLDERS', 'links.js': 'LINKS', 'work-state.js': 'STATE', 'qr.js': 'ADD_PHONE', 'add-phone.js': 'ADD_PHONE'};
    const parts = Object.keys(scripts).filter(part => page.includes('\n__SENPAI_' + scripts[part] + '__'));
    assert.equal(parts.length, count);
    const names = [...parts.map(pageOf), page].flatMap(script => [...script.matchAll(/^(?:(?:async )?function|const|let) (\w+)/gm)].map(([, name]) => name));
    assert.deepEqual(names.filter((name, at) => names.indexOf(name) !== at), [], name);
  }
});

test('the table of the folders says what each one lists, where it was added and what is wrong', () => {
  const page = foldersPage({phones: 2, documents: 1280, sources: [source('~/notes', {documents: 1184}), source('~/code', {only: 'docs', documents: 96, places: 8}),
    source('~/notes/suppliers', {from: 'page', documents: 22, inside: '~/notes'}), source('~/recipes', {problem: 'Not found'})]});
  const parts = page.foldersDetail().parts();
  assert.match(textOf(parts[2]), /^FoldersAdd a folder1,280 documents. Your 2 phones can read them too.$/);
  assert.deepEqual(cellsIn(parts).map(([, ...cells]) => cells), [['Everything inside', 'config.yaml', '1,184', 'Stop listing'], ['Only docs folders in 8 places', 'config.yaml', '96', 'Stop listing'],
    ['Already in ~/notes', 'This page', '22', 'Stop listing'], ['Not found', 'config.yaml', '', 'Stop listing']]);
  assert.ok(!textOf({children: parts.filter(Boolean)}).includes('**'));
  assert.deepEqual(plain(page.folderNotes({sources: [source('~/a', {problem: 'Not found'})], unread: [{file: 'config.yaml'}]}).map(textOf)), ['1 folder cannot be read', 'config.yaml cannot be read']);
  const damaged = foldersPage({sources: [source('~/notes')], unread: [{file: 'folders.json', why: 'the file is damaged'}]}).foldersDetail().parts();
  assert.ok(!textOf({children: damaged.filter(Boolean)}).includes('Stop listing'), 'a list that cannot be written has no button');
  const onPhone = foldersPage({isPhone: true, sources: [source('~/notes', {documents: 1})]}).foldersDetail().parts();
  assert.match(textOf(onPhone[2]), /Change the folders on your computer\.$/);
  assert.deepEqual(cellsIn(onPhone).map(([, ...cells]) => cells), [['Everything inside', '1']]);
});

test('a folder that stopped keeps its place until it is listed again, here or on another page', () => {
  const [notes, code, handbook] = ['~/notes', '~/code', '~/handbook'].map(path => source(path));
  const page = foldersPage({sources: [notes, code, handbook]});
  const stop = (one, index, at) => vm.runInContext(`stoppedFolders.set('${one.folder}', {source: ${JSON.stringify(one)}, index: ${index}, at: ${at}})`, page);
  const shownAt = (at, sources) => { vm.runInContext('documents.at = ' + at, page); return plain(page.folderRows({sources, stopped: []}).map(row => (row.isStopped ? 'stopped ' : '') + row.path)); };
  stop(code, 1, 10);
  stop(notes, 0, 20);
  assert.deepEqual(shownAt(5, [notes, code, handbook]), ['stopped ~/notes', 'stopped ~/code', '~/handbook'], 'before the new list came');
  assert.deepEqual(shownAt(30, [handbook]), ['stopped ~/notes', 'stopped ~/code', '~/handbook']);
  assert.deepEqual(shownAt(40, [code, handbook]), ['stopped ~/notes', '~/code', '~/handbook']);
});

test('a stopped folder says what is true, and can be listed again later', () => {
  const stopped = (path, more) => ({folder: '/home/ada' + path.slice(1), path, only: null, from: 'config', isGone: false, still: null, ...more});
  const list = {sources: [source('~/code')], stopped: [stopped('~/.notes'), stopped('~/code', {only: 'docs', folder: '/home/ada/code/**/docs', still: {path: '~/code', only: null, isAll: true}}),
    stopped('~/notes', {still: {path: '~/notes', only: 'docs', isAll: false}}), stopped('~/gone', {isGone: true})]};
  const page = foldersPage(list);
  const rowsOf = page => cellsIn(page.foldersDetail().parts()).slice(1).map(row => [row[0].replace(row[1], ''), row[1], row.at(-1)]);
  assert.deepEqual(rowsOf(page), [
    ['~/.notes', 'Stopped on this page', 'List again'],
    ['~/code (only docs)', 'Stopped on this page. ~/code still lists its documents.', 'List again'],
    ['~/notes', 'Stopped on this page. ~/notes (only docs) still lists a part of it.', 'List again'],
    ['~/gone', 'Stopped on this page', 'List again'],
  ]);
  const stopNow = (path, at) => vm.runInContext(`stoppedFolders.set('/home/ada${path.slice(1)}', {source: ${JSON.stringify(source(path))}, index: 0, place: null, at: ${at}}); documents.at = 5`, page);
  stopNow('~/gone', 1);
  assert.deepEqual(rowsOf(page).find(row => row[0] === '~/gone') || cellsIn(page.foldersDetail().parts())[0].slice(1, 2), ['Not listed any more.'], 'no word about files that are gone');
  stopNow('~/.notes', 2);
  assert.equal(cellsIn(page.foldersDetail().parts())[0][1], 'Not listed any more. Your files are still there.');
  vm.runInContext('Object.assign(globalThis, {stoppedQuery})', page);
  assert.equal(page.stoppedQuery(), '?stopped=%2Fhome%2Fada%2Fgone&stopped=%2Fhome%2Fada%2F.notes');
  const beforeReading = foldersPage({sources: [], stopped: []});
  vm.runInContext(`stoppedFolders.set('x', {source: ${JSON.stringify(source('~/code'))}, index: 0, place: 0, at: 9}); documents.at = 5`, beforeReading);
  assert.equal(cellsIn(beforeReading.foldersDetail().parts())[0][1], 'Stopped on this page', 'until the service said who still lists it');
  const onPhone = foldersPage({sources: list.sources, isPhone: true});
  vm.runInContext('delete documents.list.stopped', onPhone);
  assert.deepEqual(cellsIn(onPhone.foldersDetail().parts()).map(row => row.at(-1)), ['0'], 'a phone does not learn what stopped');
});

test('List again does not promise a folder that the damaged config hides', async () => {
  const page = foldersPage({sources: []});
  const said = [];
  Object.assign(page, {shown: {}, setTimeout() {}, toast: text => said.push(text), readDocuments() {}, send: async () => ({isListed: said.length === 0})});
  const listAgain = () => vm.runInContext(`undoButton(${JSON.stringify(source('~/notes'))})`, page).listeners.click();
  await listAgain();
  await listAgain();
  assert.deepEqual(said, ['notes is listed again.', 'notes comes back when config.yaml is repaired.']);
});

test('without folders the computer asks for the first one, and a phone does not', () => {
  const said = page => plain(page.foldersDetail().parts().filter(Boolean).map(textOf)).join(' ');
  const empty = {sources: [], documents: 0};
  const open = {place: 'documents'};
  const page = foldersPage(empty);
  vm.runInContext('Object.assign(globalThis, {showsFolders})', page);
  assert.equal(page.showsFolders(open), true);
  assert.match(said(page), /Which folders hold your documents\?senpai lists their Markdown files here. It never changes them.Add a folder$/);
  const onPhone = foldersPage({...empty, isPhone: true});
  vm.runInContext('Object.assign(globalThis, {showsFolders})', onPhone);
  assert.equal(onPhone.showsFolders(open), false);
  assert.match(said(onPhone), /No folder yet. Change the folders on your computer.$/);
  const damaged = foldersPage({...empty, unread: [{file: 'folders.json', why: 'the file is damaged'}]});
  assert.doesNotMatch(said(damaged), /Which folders|Add a folder/);
});

test('a person sees how much a folder adds before the press', () => {
  const page = foldersPage({sources: []});
  vm.runInContext('Object.assign(globalThis, {wayCount, addText, wayNote})', page);
  const says = way => [page.wayCount(way), page.addText(way), page.wayNote(way) && textOf(page.wayNote(way))];
  assert.deepEqual(says({documents: 1}), ['1 document', 'Add 1 document', null]);
  assert.deepEqual(says({documents: 96, places: ['till', 'web'], left: 0}), ['96 documents', 'Add 96 documents', 'In till, web']);
  assert.deepEqual(says({documents: 96, places: ['a', 'b', 'c'], left: 5}), ['96 documents', 'Add 96 documents', 'In a, b, c and 5 more']);
  assert.deepEqual(says({documents: 0}), ['0 documents', 'Add this folder', 'New Markdown files will show up in the list.']);
  assert.deepEqual(says({documents: 5000, isMore: true, copied: {documents: 4000, folder: 'libs'}}), ['More than 5,000', 'Add anyway', 'The list would open slowly. Choose a smaller folder.']);
  assert.deepEqual(says({documents: 0, isMore: true})[0], 'Not counted');
  assert.match(says({documents: 1990, copied: {documents: 1870, folder: 'old/libs'}})[2], /^1,870 are README and CHANGELOG files in old\/libs\./);
});

const {searcher, splitAroundWords, hitsNote, titleHits} = require('../assets/find.js');

test('a search waits for a pause, never runs twice at once and drops an old answer', async t => {
  t.mock.timers.enable({apis: ['setTimeout']});
  const asked = [], shown = [];
  const search = searcher(words => new Promise(answer => asked.push({words, answer})), (words, answer) => shown.push([words, answer]));
  const type = (words, ms = 0) => { search(words); t.mock.timers.tick(ms); };
  const answer = async at => { asked[at].answer('answer ' + at); await new Promise(setImmediate); };

  type('cu', 299);
  type('cup', 299);
  assert.equal(asked.length, 0, 'no search while the person types');
  t.mock.timers.tick(1);
  type('cups', 300);
  type('cups ', 0);
  assert.deepEqual(asked.map(({words}) => words), ['cup'], 'the next search waits for the one that runs');
  await answer(0);
  assert.deepEqual([asked.map(({words}) => words), shown], [['cup', 'cups'], []]);
  await answer(1);
  assert.deepEqual(shown, [['cups', 'answer 1']]);
  type('cups', 300);
  assert.equal(asked.length, 2, 'the same words are not searched again');

  type('mug', 300);
  type('mugs');
  await answer(2);
  assert.equal(asked.length, 3, 'a person who still types starts no search');
  t.mock.timers.tick(300);
  assert.equal(asked[3].words, 'mugs');
  type('', 300);
  await answer(3);
  type('mugs', 300);
  assert.deepEqual([asked.length, shown.length], [5, 1], 'a closed box drops its search and can ask again');
});

test('the words of a search are marked in any case', () => {
  assert.deepEqual(splitAroundWords('Refund a REFUND (50%)', ['refund', '(50%)']), ['', 'Refund', ' a ', 'REFUND', ' ', '(50%)', '']);
  assert.deepEqual(splitAroundWords('no cups', ['mug']), ['no cups']);
  assert.deepEqual(splitAroundWords('cups', []), ['cups']);
});

test('a search says what it did not show', () => {
  const found = (hits, total, unsearched = 0) => ({hits: Array(hits).fill({}), total, unsearched});
  assert.deepEqual(hitsNote(found(0, 0), false), ['No document has these words.']);
  assert.deepEqual(hitsNote(found(4, 4), true), []);
  assert.deepEqual(hitsNote(found(50, 80), false), []);
  assert.deepEqual(hitsNote(found(50, 80), true), ['These are the first 50 of 80. Add a word to find the others.']);
  assert.deepEqual(hitsNote(found(0, 0, 1)), ['No document has these words.', '1 document is larger than 1 MB or only in iCloud, so its text was not searched.']);
  assert.match(hitsNote(found(1, 1, 3))[0], /^3 documents are .* their text/);
});

const shelf = {folders: [{path: '/home/ada/shop', name: 'shop'}, {path: '/home/ada/notes', name: 'notes'}], sources: [source('~/shop')], unread: [], documents: [
  {folder: 0, name: 'docs/refund.md', title: 'Rules for buyers', changed: 30},
  {folder: 1, name: 'cups/faq.md', title: 'Partial REFUND', changed: 20},
  {folder: 1, name: 'refund/plan.md', title: null, changed: 10},
]};

test('a title search needs every word in the title or the file name, not in the folder', () => {
  const found = (...words) => titleHits(shelf, words).map(({path}) => path);
  assert.deepEqual(found('Refund'), ['/home/ada/shop/docs/refund.md', '/home/ada/notes/cups/faq.md']);
  assert.deepEqual(found('refund', 'buyers'), ['/home/ada/shop/docs/refund.md'], 'one word in each');
  assert.deepEqual(found('plan.md'), ['/home/ada/notes/refund/plan.md'], 'a document without a title');
  assert.deepEqual(found('shop'), []);
  const many = {...shelf, documents: Array(80).fill(shelf.documents[0])};
  assert.equal(titleHits(many, ['refund']).length, 50, 'as many as the service gives');
});

function finderPage() {
  const asked = [];
  const page = foldersPage({sources: []});
  Object.assign(page, {setTimeout, clearTimeout, encodeURIComponent, list: {scrollTop: 9}, shown: {pick: null}, mark() {}, draw: (host, parts) => host.replaceChildren(...parts.filter(Boolean)),
    pathAddress: path => path, ask: path => new Promise((resolve, reject) => asked.push({path, lost: () => reject(new Error('lost')), answer: (body, status = 200) => resolve({status, body: JSON.stringify(body)})}))});
  vm.runInContext(pageOf('find.js') + 'documents = {error: "", list: ' + JSON.stringify(shelf) + '}; Object.assign(globalThis, {opened: documentsList})', page);
  const parts = page.opened();
  parts[0].isConnected = true;
  const [input] = all(parts, node => node.tag === 'input');
  const statusOf = () => textOf(all(parts, node => node.className === 'status')[0]);
  return {asked, parts, page, statusOf, rows: () => rowsIn(parts).map(row => row.name + ' | ' + row.sub), type: text => { input.value = text; input.listeners.input(); },
    press: label => all(parts, node => node.tag === 'button' && (node.title || textOf(node)) === label)[0].listeners.click(), settle: () => new Promise(setImmediate)};
}

test('the documents show titles at once and the text after a pause, and a failure keeps the titles', async t => {
  t.mock.timers.enable({apis: ['setTimeout']});
  const {asked, parts, page, statusOf, rows, type, press, settle} = finderPage();
  const days = rows();
  const titles = ['Rules for buyers | shop · docs/refund.md', 'Partial REFUND | notes · cups/faq.md'];
  assert.equal(statusOf(), '3 in 2 folders');
  type('r');
  assert.deepEqual([rows(), statusOf()], [days, '3 in 2 folders'], 'one letter changes nothing');
  type('refund');
  assert.deepEqual([rows(), statusOf(), titlesIn(parts)], [titles, 'Searching documents…', ['In the title or file name']]);
  t.mock.timers.tick(300);
  assert.equal(asked[0].path, 'search?q=refund');
  asked[0].lost();
  await settle();
  assert.deepEqual([rows(), statusOf()], [titles, 'The senpai service did not answer.Try again']);

  press('Try again');
  assert.equal(statusOf(), 'Searching documents…');
  t.mock.timers.tick(300);
  const hit = (name, title, text) => ({path: '/home/ada/shop/' + name, folder: 'shop', name, title, changed: 5, text});
  asked[1].answer({hits: [hit('docs/refund.md', 'Rules for buyers', null), hit('docs/till.md', 'Till', 'pay a refund')], total: 2, unsearched: 1, problems: []});
  await settle();
  assert.deepEqual([rows(), statusOf(), titlesIn(parts)], [['Rules for buyers | shop · docs/refund.md', 'Till | shop · pay a refund'], '2 documents have this word', ['In the title or file name', 'In the text']]);
  assert.match(textOf(parts[1]), /1 document is larger than 1 MB/);
  assert.equal(page.opened()[0], parts[0], 'a new drawing keeps the field');
  assert.equal(statusOf(), '2 documents have this word');

  press('Clear search');
  assert.deepEqual([rows(), statusOf()], [days, '3 in 2 folders']);
});

test('a search says so when nothing has the words', async t => {
  t.mock.timers.enable({apis: ['setTimeout']});
  const {asked, statusOf, rows, type, settle} = finderPage();
  type('blue voucher');
  t.mock.timers.tick(300);
  asked[0].answer({hits: [], total: 0, unsearched: 0, problems: []});
  await settle();
  assert.deepEqual([rows(), statusOf()], [[], 'No document has these words.']);
});

test('the open document stays during a search that does not list it', () => {
  const page = fakeShopPage('#/documents');
  page.run('shown = {pick: "#/documents/home/ada/shop/till.md"}; Object.assign(globalThis, {openedNow: opened})');
  const isOpen = isSearching => { page.context.finder = {isSearching: () => isSearching}; return page.context.openedNow({place: 'documents'}, false).document; };
  assert.equal(isOpen(true), '/home/ada/shop/till.md');
  assert.equal(isOpen(false), undefined, 'without a search the list decides');
});

// A barcode reader read these grids when they were recorded.
test('a QR code stays the one that a camera reads', () => {
  const sum = text => require('node:crypto').createHash('sha256').update(qrCode(text).map(row => row.map(Number).join('')).join('\n')).digest('hex');
  assert.equal(sum('https://desk.example.ts.net/'), '64119702019ad1a5e3aa1c4b946acac16d593d2c596b3a4f01b5b0b780b7e8e4');
  assert.equal(sum('https://desk.example.ts.net:8443/'), '226029d9e0c1849bd667950e47f1949cefe1e979caeaa2ee266caadfc21a0274');
  assert.equal(qrCode('x'.repeat(106)).length, 41);
  assert.equal(qrCode('x'.repeat(107)), null, 'a longer address shows only as text');
});

function linksPage(text, files = {}) {
  const lines = [], node = (tag, className, ...children) => ({tag, className, dataset: {}, classList: {add() {}}, children: children.filter(child => child !== null && child !== '')});
  const page = pageOf('work.html');
  const listeners = {};
  const context = vm.createContext({URL, listeners, location: {hash: ''}, addEventListener: (type, listener) => { listeners[type] = listener; }, document: {addEventListener: (type, listener) => { listeners[type] = listener; }}, markdownit: vendorModule('markdown-it.min.js'), md: {renderer: {rules: {}}},
    decoded: text => { try { return decodeURIComponent(text); } catch { return text; } }, folder: path => path.split('/').pop(), el: node,
    link: (className, href, ...children) => ({...node('a', className, ...children), href}), outside: anchor => ({...anchor, target: '_blank', rel: 'noopener noreferrer'}),
    scrollBackToSought() {}, ask: async address => { lines.push(address); return {status: files.status || 200, body: JSON.stringify({paths: files.paths || {}, notes: files.notes || {}})}; }});
  vm.runInContext(page.match(/const documentAddress = .*\n/)[0] + page.match(/const isMarkdown = .*\n/)[0] + page.match(/function splitProperties\([\s\S]*?\n\}/)[0] + pageOf('links.js'), context);
  const start = (isWanted = () => true) => context.readLinks('/home/ada/a b.md', {text, path: '/home/ada/a b.md'}, isWanted);
  const read = async isWanted => { const reading = start(isWanted); await reading.done; return reading; };
  return {asked: lines, context, start, read};
}

test('the page asks where each target of a document leads, once and never for an address outside', async () => {
  const text = '# Cups\n\n[a](b%20c.md#x) [again](<b c.md?raw>) [top](#cups) ![p](../p.png) ![](https://shop.example/l.png) [w](//shop.example) [m](mailto:a@shop.example)\n\n'
    + '`[[no]]` [[1]](https://shop.example) [[Mugs|the mugs]] [[Mugs#Big]] [[#Cups]] ![[cup.png|80]] [[]] [[|x]]\n\n```\n[[code]]\n```\n\n| a |\n|---|\n| [[Pots\\|pots]] |\n';
  const {asked, read} = linksPage(text);
  await read();
  assert.deepEqual(asked, ['links/home/ada/a%20b.md?path=b%2520c.md&path=..%2Fp.png&note=Mugs&note=cup.png&note=Pots']);
  const plainText = linksPage('Only words, notes.md and https://shop.example\n');
  await plainText.read();
  assert.deepEqual(plainText.asked, [], 'a document without a link costs no question');
});

test('only a listed document and an address outside are links', async () => {
  const files = {paths: {'b.md': {path: '/home/ada/#b?.md'}, 'p.png': {path: '/home/ada/p.png', isImage: true}, 'a%20b.md': {path: '/home/ada/a b.md'}}, notes: {Mugs: {path: '/home/ada/mugs.md'}}};
  const {context, read} = linksPage('# Cups\n\n## Big cups\n\n[](b.md) [](a%20b.md) [](gone.md) [](p.png) [](till.rs) [](plans/) [[Mugs]] [[Pots]] [[map.svg]] [[constructor]] [[__proto__]]', files);
  const {env} = await read();
  const place = (address, kind = 'path') => {
    const {tag, href, target, rel, dataset} = context.placeLink(kind === 'path' ? context.targetOf(address) : {path: address, heading: ''}, kind, env, ['text']);
    return tag === 'a' ? [href, ...(target ? [target, rel] : [])] : dataset.why || 'text';
  };
  assert.deepEqual(place('b.md#Big%20one'), ['#/documents/home/ada/%23b%3F.md#Big%20one']);
  assert.deepEqual(place('Mugs', 'note'), ['#/documents/home/ada/mugs.md']);
  assert.deepEqual(place('#big-cups'), ['#/documents/home/ada/a%20b.md#big-cups']);
  assert.deepEqual([place('#none'), place('a%20b.md#none'), place('gone.md'), place('Pots', 'note'), place('constructor', 'note'), place('__proto__', 'note')], Array(6).fill('not found'));
  assert.deepEqual([place('p.png'), place('till.rs'), place('plans/'), place('map.svg', 'note')], Array(4).fill('not a document'));
  for (const address of ['https://shop.example/a', 'HTTPS://shop.example/a', '//shop.example/a', '/\\shop.example/a', '\\\\shop.example/a', '\\/shop.example/a', 'https:shop.example/a']) {
    assert.deepEqual(place(address), ['https://shop.example/a', '_blank', 'noopener noreferrer'], address);
  }
  for (const address of ['javascript:alert(1)', 'JaVaScRiPt:alert(1)', 'data:text/html,a', 'file:///etc/hosts', 'blob:https://shop.example/a', 'shop:open', 'mailto:a@shop.example', 'https://', '#', '']) {
    assert.equal(place(address), 'text', address);
  }
  const unknown = await linksPage('[b](b.md)', {status: 500}).read();
  assert.equal(context.placeLink({path: 'b.md'}, 'path', unknown.env, ['text']).dataset.why, undefined, 'nothing is called missing when senpai cannot say it');
});

test('names in a document stay text', async () => {
  const bad = '<img src=x onerror=alert(1)>';
  const {context, read} = linksPage(`[[${bad}]] ![[${bad}.png]] ![${bad}](p.png) [${bad}](b.md)\n`);
  const {tokens, env} = await read();
  env.places = [];
  const reader = context.markdownOfDocuments();
  assert.equal(reader.renderer.render(tokens, reader.options, env).replace(/&lt;img src=x onerror=alert\(1\)&gt;/, 'BAD'),
    '<p><i data-at="0"></i> <i data-at="1"></i> <i data-at="2"></i> <a href="b.md">BAD</a></p>\n');
  assert.deepEqual(plain(context.placeWiki(env.places[0].wiki, env).children), [bad]);
  assert.equal(env.places[2].alt, bad);
});

test('an image outside is not shown, and one that cannot be shown says why with its name', async () => {
  const {context, read} = linksPage('![[a.png]] ![](pics/b%20c.png)', {notes: {'a.png': {path: '/n/a.png', isImage: true, isLarge: true}}});
  const {env} = await read();
  const outside = context.placeImage({outside: 'https://shop.example/l.png'}, 'path', env, 'Logo');
  assert.deepEqual([outside.children[0], outside.children[1].href, outside.children[1].children], ['Logo: ', 'https://shop.example/l.png', ['https://shop.example/l.png']]);
  const said = (path, kind) => { const {dataset, children} = context.placeImage({path}, kind, env, 'A cup'); return [...children, dataset.why]; };
  assert.deepEqual(plain(said('a.png', 'note')), ['a.png', 'larger than 10 MB']);
  assert.deepEqual(plain(said('pics/b%20c.png', 'path')), ['b c.png', 'not found']);
  assert.deepEqual(plain(said(undefined, 'path')), ['A cup', 'not shown']);
  assert.deepEqual(plain(said('pics/map%20b.SVG', 'path')), ['A cup', 'drawing, not shown']);
  const wiki = name => { const {dataset, children} = context.placeWiki({isShown: true, target: 'pics/map.svg', heading: '', name}, env); return [...children, dataset.why]; };
  assert.deepEqual(plain(['The till', '', '300'].map(wiki)), [['The till', 'drawing, not shown'], ['map.svg', 'drawing, not shown'], ['map.svg', 'drawing, not shown']]);
});

test('a link finds its heading by the name of GitHub or by its text', async () => {
  const {context, read} = linksPage('---\na: b\n---\n# Cups & mugs\n\n## Size\n\n## Color\n\n### Size\n\n## Büro 2.0: `x_y`\n\n> ## In a quote\n');
  const {env: {headings}, tokens} = await read();
  const find = asked => context.findHeading(headings, asked);
  assert.deepEqual(['cups--mugs', 'Cups & mugs', 'size', 'size-1', 'Color#Size', 'Size#Size', 'büro-20-x_y', 'Büro 2.0: x_y', 'in-a-quote'].map(find), [0, 0, 1, 3, 3, 3, 4, 4, 5]);
  assert.deepEqual(['', 'gone', 'Color#gone', '^block', '&'].map(find), Array(5).fill(-1));
  assert.deepEqual(tokens.filter(token => token.type === 'heading_open').map(token => token.attrGet('data-heading')), ['0', '1', '2', '3', '4', '5']);
});

test('many open brackets do not keep the page busy', async () => {
  const page = linksPage('[[a|'.repeat(20000) + ']]');
  const start = performance.now();
  await page.read();
  assert.ok(performance.now() - start < 2000, Math.round(performance.now() - start) + ' ms');
});

test('the text of a document is there before senpai says where its links lead', async () => {
  const {context, start} = linksPage('[b](b.md) [gone](gone.md)', {paths: {'b.md': {path: '/home/ada/b.md'}}});
  const reading = start(), {env} = reading, shown = [];
  assert.ok(reading.tokens.length && !reading.key);
  for (const path of ['b.md', 'gone.md']) {
    const node = context.placeLink({path, heading: ''}, 'path', env, ['text']);
    assert.deepEqual([node.tag, node.dataset.why], ['span', undefined], 'nobody is told that a link is dead before it is known');
    Object.assign(node, {childNodes: node.children, replaceWith: now => shown.push(now.href || now.dataset.why)});
  }
  await reading.done;
  assert.deepEqual(shown, ['#/documents/home/ada/b.md', 'not found']);
  assert.match(reading.key, /home.ada.b\.md/);
});

test('questions about links end when the person leaves, and have a limit for each document', async () => {
  const many = linksPage(Array.from({length: 5000}, (_, i) => `[[Cup ${i}]]`).join('\n'));
  const {env} = await many.read();
  assert.equal(many.asked.length, 10);
  const why = number => many.context.placeLink({path: 'Cup ' + number, heading: ''}, 'note', env, ['text']).dataset.why;
  assert.deepEqual([why(1999), why(2000)], ['not found', 'too many links']);
  const left = linksPage(Array.from({length: 5000}, (_, i) => `[[Cup ${i}]]`).join('\n'));
  const reading = await left.read(() => left.asked.length < 2);
  assert.deepEqual([left.asked.length, reading.isStopped], [2, true]);
});

test('a document that is open again asks again for the links that it did not get', async () => {
  const {asked, context} = linksPage('', {paths: {'b.md': {path: '/n/b.md'}}});
  let address = {place: 'documents'};
  Object.assign(context, {setTimeout, route: () => address});
  const answer = {}, read = drawn => context.readingOf(answer, '/n/a.md', {text: '[b](b.md)', path: '/n/a.md'}, drawn);
  const {ask} = context;
  context.ask = async () => { throw new Error('no answer'); };
  const first = await read(null);
  assert.equal(first.isStopped, true, 'the text still shows');
  await assert.rejects(read(first), /no answer/);
  let asks = 0, isOld = false;
  Object.assign(context, {isStale: () => isOld, ask: async () => { asks++; return {status: 500, body: '{}'}; }});
  assert.equal(await read(first), first, 'an answer without links changes nothing');
  assert.equal((await read(first), asks), 1, 'an error is not asked again at each refresh');
  isOld = true;
  let reply;
  context.ask = async path => { await new Promise(go => { reply = go; }); return ask(path); };
  const slow = [read(first), read(first)];
  await new Promise(go => setTimeout(go));
  reply();
  const [whole, again] = await Promise.all(slow);
  assert.deepEqual([whole === again, whole.isStopped, asked.length], [true, false, 1], 'a document that opened by itself has no address of its own');
  assert.equal(context.hasOtherLinks(first, whole), true, 'the links are drawn');
  assert.deepEqual([context.hasOtherLinks(whole, whole), context.hasOtherLinks(whole, {key: whole.key}), context.hasOtherLinks(undefined, undefined)], [false, false, false]);
  assert.equal(await read(whole), whole);
  context.ask = () => new Promise(() => {});
  const waiting = {}, slowText = await context.readingOf(waiting, '/n/a.md', {text: '[b](b.md)', path: '/n/a.md'}, null);
  assert.equal(await context.readingOf(waiting, '/n/a.md', {text: '[b](b.md)', path: '/n/a.md'}, slowText), slowText, 'a press on a heading does not wait for the links');
});

test('a note is found when the disk spells its name in another way', async () => {
  const oneLetter = 'Caf\u00e9', twoLetters = 'Cafe\u0301';
  for (const [text, disk] of [[oneLetter, twoLetters], [twoLetters, oneLetter], [oneLetter, oneLetter]]) {
    const {context, read} = linksPage(`[[${text}]]`, {notes: {[disk]: {path: '/n/cafe.md'}}});
    const {env} = await read();
    assert.equal(context.placeLink({path: text, heading: ''}, 'note', env, ['text']).href, '#/documents/n/cafe.md');
  }
});

test('the link back names what Back opens', () => {
  const {context} = linksPage('');
  const entries = [{hash: '#/documents/n/cups.md', state: null}], app = {title: 'Paper cups', back: null};
  const current = () => entries.at(-1);
  Object.assign(context, {
    link: (className, href, text) => ({children: [text], addEventListener() {}}), shown: {key: '#/documents'}, route: () => pageRoute(current().hash), detail: {scrollTop: 0}, stopScrollingBack() {}, dispatchEvent() {}, HashChangeEvent: class {},
    app: {querySelector: query => query === 'h1' ? {textContent: app.title} : query === '.back' ? {replaceWith: node => { app.back = node.children[0]; }} : null},
    history: {get state() { return current().state; }, pushState: (state, _, hash) => entries.push({hash, state}), replaceState: state => { current().state = state; }},
  });
  Object.defineProperty(context.location, 'hash', {get: () => current().hash});
  const show = title => { app.title = title; context.showPlace(context.route()); return app.back; };
  const click = hash => context.listeners.click({target: {closest: () => ({hash})}, preventDefault() {}});
  assert.equal(show('Paper cups'), '‹ Documents');
  click('#/documents/n/milk.md');
  assert.equal(show('Milk'), '‹ Paper cups');
  click('#/documents/n/milk.md#delivery');
  assert.equal(show('Milk'), '‹ Milk', 'a heading in the same document');
  entries.pop();
  assert.equal(show('Milk'), '‹ Paper cups');
  click('#/documents/n/b%20eans.md');
  click('#/documents/n/lids.md');
  assert.equal(show('Lids'), '‹ b eans', 'two fast clicks: the document between them never showed');
  entries.pop();
  assert.equal(show('Beans'), '‹ Milk');

  entries.splice(0, entries.length, {hash: '#/documents', state: null});
  app.title = 'Paper cups';
  context.showPlace({place: 'documents', document: '/n/cups.md'});
  click('#/documents/n/cups.md#size');
  assert.equal(show('Paper cups'), '‹ Paper cups', 'the first document opens without an address of its own');
  click('#/documents/n/milk.md');
  show('Milk');
  click('#/documents/n/cups.md#size');
  assert.equal(show('Paper cups'), '‹ Milk');
  entries.length -= 2;
  context.listeners.popstate();
  assert.equal(app.back, '‹ Paper cups', 'two steps back can lead to the same address');

  Object.assign(context.detail, {scrollTop: 500});
  context.listeners.scroll({target: context.detail});
  entries.push({hash: '#/running', state: null});
  context.listeners.hashchange();
  context.detail.scrollTop = 0;
  context.listeners.scroll({target: context.detail});
  click('#/documents/n/milk.md');
  assert.equal(show('Milk'), '‹ Documents', 'a page that is not a document has no title here');
  entries.length -= 2;
  app.title = 'Running';
  context.listeners.popstate();
  show('Paper cups');
  assert.equal(context.detail.scrollTop, 500, 'another page does not move a document');
});

test('the address of a document can name a heading', () => {
  assert.deepEqual(pageRoute('#/documents/home/ada/%23a.md#Big%20one%23two'), {place: 'documents', document: '/home/ada/#a.md', heading: 'Big one#two'});
  assert.deepEqual(pageRoute('#/documents/home/ada/a.md#'), {place: 'documents', document: '/home/ada/a.md'});
  assert.deepEqual(pageRoute('#shop/2/a%23b.md'), {place: 'work', work: 'shop', task: '2', file: 'a#b.md'});
});

const {questionThreads, situationOf, labelOf} = require('../assets/review-questions.js');
const shopLine = number => ({scope: 'line', repository: '/repo', path: 'src/example.js', side: 'new', start_line: number, end_line: number});
const asked = (number, state, more = {}) => ({number, id: 'q' + number, follows: null, about: shopLine(2), text: 'Question ' + number, age: 5, given_age: 5, state,
  answer: state === 'answered' ? 'Answer ' + number : undefined, ...more});
const talkOf = (questions, more = {}) => ({can_answer: true, takes: true, listens: true, changed: false, ended: null, revision: 1, questions, ...more});

test('the state of a question says only what senpai knows', () => {
  const of = (questions, more = {}, {since = 0, isLost = false} = {}) => situationOf(questions.at(-1), {data: talkOf(questions, more), since, isLost});
  assert.equal(of([asked(1, 'answered')], {ended: 'stopped'}), 'answered');
  assert.equal(of([asked(1, 'given')], {ended: 'stopped'}), 'ended');
  assert.equal(of([asked(1, 'given')], {}, {isLost: true}), 'lost');
  assert.equal(of([asked(1, 'given')], {listens: false}), 'given');
  assert.equal(of([asked(1, 'given')], {listens: false}, {since: 295}), 'long');
  assert.equal(of([asked(1, 'waits')], {listens: false}), 'away');
  assert.equal(of([asked(1, 'waits')]), 'going');
  assert.equal(of([asked(1, 'waits')], {}, {since: 400}), 'untaken');
  assert.equal(of([asked(1, 'given'), asked(2, 'waits')], {listens: false}), 'next');
  assert.equal(of([asked(1, 'given', {given_age: 290}), asked(2, 'waits')], {listens: false}, {since: 20}), 'behind');
  assert.equal(of([asked(1, 'given'), asked(2, 'waits'), asked(3, 'waits')], {listens: false}), 'later');
  for (const now of ['answered', 'ended', 'lost', 'given', 'long', 'away', 'going', 'untaken', 'next', 'behind', 'later']) assert.equal(labelOf(now, 24, false).length, 2, now);
  assert.deepEqual(labelOf('given', 24), ['Waiting 24 s', '']);
  assert.deepEqual(labelOf('long', 384), ['Waiting 6 min', 'warn']);
});

test('a question and what follows it are one thread', () => {
  const threads = questionThreads([asked(1, 'answered'), asked(2, 'waits'), asked(3, 'waits', {follows: 1})]);
  assert.deepEqual(threads.map(({number, turns}) => [number, turns.map(turn => turn.number)]), [[1, [1, 3]], [2, [2]]]);
});

function talkPage(setup = page([line('context', 1, 1), line('add', null, 2), line('add', null, 3)])) {
  const {context, state, ui} = setup;
  const posts = [];
  const replies = [];
  const body = context.document.body;
  body.append(ui.composer);
  Object.assign(state, {data: state.data || {}});
  Object.assign(context, {crypto, newId: () => crypto.randomUUID(), AbortController, setTimeout: () => 0, PHONE: false, keepDraft() {}, renderFooter() {}, askOutcome: async () => ({state: 'unknown'}), reviewText: () => ui['review-comment'].value || ''});
  Object.assign(context.boot, {url: '/review/'});
  context.document.createElementNS = (_, tag) => new Element(tag);
  Object.assign(context.document, {activeElement: body, hidden: false, addEventListener() {}});
  context.refreshThreads = () => context.markThreadedRows();
  context.hideComposer = () => { state.pendingTarget = null; ui.composer.hidden = true; };
  context.postAction = async (url, sent) => {
    assert.ok(url.endsWith('?turn=1'), url);
    posts.push([url.slice(0, -'?turn=1'.length), JSON.parse(sent)]);
    const reply = await replies.shift();
    if (reply instanceof Error) throw reply;
    return {ok: reply.status === 200, status: reply.status, json: async () => reply.body || {}};
  };
  context.talkSetup = data => { context.data = data; vm.runInContext('takeQuestions(data)', context); };
  vm.runInContext('talk.composer = el("composer")', context);
  const cards = () => ui.diff.querySelectorAll('.q-card');
  const press = (node, name) => node.querySelectorAll('button').find(button => button.textContent === name).listeners.click();
  return {...setup, posts, replies, cards, press, take: context.talkSetup, said: () => ui.message.textContent, settle: () => new Promise(resolve => setImmediate(resolve))};
}

test('an answer comes under the line of its question, as plain text', () => {
  const {state, ui, context, cards, take, said} = talkPage();
  take(talkOf([asked(1, 'given'), asked(2, 'waits', {about: shopLine(3)})], {listens: false}));
  assert.equal(cards().length, 2);
  assert.ok(context.diffRow(0, 1, 'new').classes.has('asked'));
  assert.match(cards()[0].textContent, /line 2Waiting 5 sQuestion 1The agent has your question\.Take it back/);
  assert.match(cards()[1].textContent, /line 3Next in line/);
  state.threads.push({id: 1, text: 'A comment', target: shopLine(2)});
  context.markThreadedRows();
  const [first] = cards();
  assert.ok(first.parent.children[first.parent.children.indexOf(first) - 1].classes.has('thread-card'), 'the comment stays first');
  take(talkOf([asked(1, 'answered', {answer: '<b>Yes</b>'}), asked(2, 'given', {about: shopLine(3)})]));
  assert.match(cards()[0].textContent, /New answer.*<b>Yes<\/b>/);
  assert.match(said(), /The agent answered: Question 1/);
  assert.equal(cards()[0].querySelectorAll('b').length, 0);
  take(talkOf([asked(1, 'answered', {answer: '<b>Yes</b>'})]));
  assert.equal(cards().length, 1);
  assert.equal(context.diffRow(0, 2, 'new').classes.has('asked'), false);
});

test('typed words stay while the questions change around them', () => {
  const {cards, take, context} = talkPage();
  take(talkOf([asked(1, 'answered')]));
  const field = cards()[0].querySelector('textarea');
  field.value = 'And five';
  field.listeners.input();
  take(talkOf([asked(1, 'answered'), asked(2, 'given', {follows: 1})]));
  assert.equal(cards()[0].querySelector('textarea'), field);
  take(talkOf([asked(1, 'answered'), asked(2, 'answered', {follows: 1})], {ended: 'stopped'}));
  assert.equal(cards()[0].querySelector('textarea'), field);
  assert.equal(field.value, 'And five');
  context.renderDiff();
  assert.equal(cards()[0].querySelector('textarea'), field);
});

test('a question goes out once, also after a double click and a lost reply', async () => {
  const {context, ui, take, posts, replies, said, state, cards, press, settle} = talkPage();
  take(talkOf([]));
  context.openComposer(shopLine(2));
  assert.equal(ui['composer-ask'].hidden, false);
  ui['composer-text'].value = 'Why two?';
  replies.push(new Error('lost'));
  await Promise.all([context.askFromComposer(), context.askFromComposer()]);
  assert.equal(posts.length, 1);
  assert.equal(ui.composer.hidden, false);
  assert.equal(ui['composer-text'].value, 'Why two?');
  assert.match(said(), /No answer came back/);
  replies.push({status: 200});
  await context.askFromComposer();
  assert.equal(posts[1][1].id, posts[0][1].id);
  assert.deepEqual(plain(posts[1][1].about), shopLine(2));
  assert.equal(ui.composer.hidden, true);
  assert.equal(state.pendingTarget, null);
  context.openComposer(shopLine(2));
  ui['composer-text'].value = 'Why two?';
  replies.push({status: 409, body: {error: 'This agent takes no questions.'}});
  await context.askFromComposer();
  assert.notEqual(posts[2][1].id, posts[1][1].id);
  assert.equal(said(), 'This agent takes no questions.');
  assert.equal(ui['composer-text'].value, 'Why two?');
  replies.push(new Error('lost'), {status: 200}, {status: 200});
  await context.askFromComposer();
  take(talkOf([asked(1, 'waits', {id: posts[3][1].id})]));
  await press(cards()[0], 'Take it back');
  await settle();
  await context.askFromComposer();
  assert.equal(posts[4][0], '/review/api/take-back');
  assert.notEqual(posts[5][1].id, posts[3][1].id, 'senpai refuses the id of a question that was taken back');
});

test('a question whose reply was lost goes out once, also when another one is taken back', async () => {
  const {context, ui, take, posts, replies, cards, press, settle} = talkPage();
  take(talkOf([asked(1, 'waits')]));
  context.openComposer(shopLine(3));
  ui['composer-text'].value = 'Why three?';
  replies.push(new Error('lost'), {status: 200}, {status: 200});
  await context.askFromComposer();
  await press(cards()[0], 'Take it back');
  await settle();
  await context.askFromComposer();
  assert.deepEqual(posts.map(([url]) => url.split('/').pop()), ['ask', 'take-back', 'ask']);
  assert.equal(posts[2][1].id, posts[0][1].id);
});

test('an agent that cannot answer gets no Ask button', () => {
  const {context, ui, take, cards} = talkPage();
  take(talkOf([], {can_answer: false, takes: false, listens: false}));
  context.openComposer(shopLine(2));
  assert.equal(ui['composer-ask'].hidden, true);
  assert.equal(ui['composer-save'].hidden, false);
  assert.equal(ui['composer-text'].placeholder, 'What should change?');
  assert.equal(cards().length, 0);
  take(talkOf([]));
  assert.equal(ui['composer-ask'].hidden, false);
});

test('a question becomes a comment only when the agent has not answered it', async () => {
  const {state, take, cards, press, replies, posts, said, settle} = talkPage();
  take(talkOf([asked(1, 'waits')], {listens: false}));
  assert.match(cards()[0].textContent, /Not delivered/);
  replies.push({status: 409, body: {error: 'The agent answered this question already.'}});
  press(cards()[0], 'Make it a comment');
  await settle();
  assert.equal(state.threads.length, 0);
  assert.equal(said(), 'The agent answered this question already.');
  replies.push(new Error('lost'));
  press(cards()[0], 'Make it a comment');
  await settle();
  assert.deepEqual(plain(state.threads), [{id: state.threads[0].id, resolved: false, text: 'Question 1', target: shopLine(2)}]);
  assert.match(said(), /maybe has your question too/);
  assert.deepEqual(posts.map(([url, sent]) => [url, sent.number]), [['/review/api/take-back', 1], ['/review/api/take-back', 1]]);
});

test('two fast presses on a question make one comment', async () => {
  for (const about of [shopLine(2), {scope: 'review'}]) {
    for (const reply of [{status: 200}, new Error('lost')]) {
      const {state, ui, take, cards, press, replies, posts, said, settle} = talkPage();
      take(talkOf([asked(1, 'waits', {about})], {listens: false}));
      replies.push(reply, {status: 200}, {status: 200}, {status: 200});
      const [card] = cards();
      press(card, 'Make it a comment');
      press(card, 'Make it a comment');
      press(card, 'Take it back');
      await settle();
      assert.equal(posts.length, 1);
      assert.match(said(), /It is a comment now/);
      press(card, 'Make it a comment');
      await settle();
      assert.equal(state.threads.length + (ui['review-comment'].value || '').split('\n').filter(Boolean).length, 1, 'also after the answer');
    }
  }
});

test('a second press while a decision is on its way sends nothing', async () => {
  const sent = [], said = [];
  let answer;
  const context = vm.createContext({state: {threads: []}, boot: {url: '/review/', decisionUrl: 'api/doc-decision'}, DECISION_WORDS: {}, questionsAsComments: () => [],
    el: () => ({value: ''}), say: text => said.push(text), dropDraft() {}, followDecision: async () => {}, postAction: (_, body) => { sent.push(JSON.parse(body).decision); return new Promise(go => { answer = go; }); }});
  vm.runInContext('const draft = {turn: 1};' + pageFunction('isClosed') + '\nasync ' + pageFunction('sendChange') + '\nasync ' + pageFunction('sendDecision'), context);
  const refused = context.sendDecision('approve');
  assert.equal(await context.sendDecision('request-changes'), false);
  answer({ok: false, status: 400, json: async () => ({error: 'Too long.'})});
  assert.equal(await refused, false);
  const approved = context.sendDecision('approve');
  answer({ok: true});
  assert.equal(await approved, true);
  assert.equal(await context.sendDecision('request-changes'), false);
  assert.deepEqual([sent, said], [['approve', 'approve'], ['Too long.']]);
});

test('a proposed change waits for the person, and becomes a comment at its place', () => {
  const {state, take, cards, press} = talkPage();
  const answered = asked(1, 'answered', {change: 'Let go at once.'});
  take(talkOf([answered]));
  press(cards()[0], 'Keep the code');
  assert.match(cards()[0].textContent, /You keep the code as it is\./);
  assert.equal(state.threads.length, 0);
  take(talkOf([{...answered, change: 'Let go later.'}]));
  press(cards()[0], 'Add to my comments');
  assert.deepEqual(plain(state.threads), [{id: state.threads[0].id, resolved: false, text: 'Let go later.', target: shopLine(2)}]);
  assert.match(cards()[0].textContent, /In your comments\./);
  state.threads = [];
  take(talkOf([{...answered, change: 'Let go later.'}]));
  assert.match(cards()[0].textContent, /Add to my comments/, 'a deleted comment can come back');
});

test('a page that nobody looks at holds no connection', async () => {
  const {context, settle} = talkPage();
  const seen = [];
  const listeners = [];
  Object.assign(context.document, {hidden: true, addEventListener: (_, listener) => listeners.push(listener)});
  context.fetch = async url => { seen.push(url); return {ok: true, json: async () => talkOf([], {revision: 7, ended: seen.length > 1 ? 'approve' : null})}; };
  const end = vm.runInContext('followQuestions()', context);
  await settle();
  assert.deepEqual(seen, []);
  context.document.hidden = false;
  listeners.forEach(listener => listener());
  await end;
  assert.deepEqual(seen, ['/review/api/questions', '/review/api/questions?seen=7']);
});

test('a part, a section and the whole change take a question, and each answer stays there', async () => {
  const setup = linkedPage();
  setup.context.jumpToLine = () => {};
  const {context, ui, take, cards, press, posts, replies, state} = talkPage(setup);
  const about = {part: {scope: 'part', id: 'total', name: 'Total'}, section: {scope: 'section', name: 'Title'}, review: {scope: 'review'}};
  take(talkOf([asked(1, 'answered', {about: about.part}), asked(2, 'given', {about: about.review})]));
  setup.press('part-total');
  const pane = () => ui.diff.querySelector('.guide-pane');
  assert.match(pane().textContent, /Question 1Agent/);
  assert.match(ui.diff.firstElementChild.textContent, /Your question · Whole changeWaiting 5 sQuestion 2/);
  const badge = key => ui.diff.querySelector('[data-key="' + key + '"]').querySelector('.q-badge')?.textContent;
  assert.deepEqual([badge('part-total'), badge('part-order')], ['?', undefined]);
  setup.press('part-order');
  assert.doesNotMatch(pane().textContent, /Question 1/);
  pane().querySelector('.q-ask').listeners.click();
  assert.deepEqual([ui['composer-save'].hidden, ui['composer-ask'].hidden, ui['composer-where'].textContent], [true, false, 'About: Order']);
  ui['composer-text'].value = 'Who is the buyer?';
  replies.push({status: 200});
  await context.askFromComposer();
  assert.deepEqual(plain(posts[0][1].about), {scope: 'part', name: 'order'});
  take(talkOf([asked(1, 'answered', {about: about.part}), asked(3, 'waits', {about: shopLine(3), follows: null})]));
  assert.equal(badge('part-total'), '2 ?');
  assert.equal(ui.diff.querySelectorAll('.q-strip').length, 0);
  context.setReviewView('section-1');
  assert.equal(cards().length, 0);
  press(ui['q-head'], '2 questions');
  const rows = ui['q-list'].querySelector('tbody').children;
  assert.deepEqual(rows.map(row => row.textContent), ['Question 1TotalAnswered', 'Question 3example.js, line 3Waiting 5 s']);
  rows[0].listeners.click();
  assert.ok(ui['q-list'].hidden);
  assert.match(pane().textContent, /Question 1Agent/);
});

test('the head says when an agent takes no questions', () => {
  const {ui, take, press, state} = talkPage(linkedPage());
  take(talkOf([], {can_answer: false, takes: false, listens: false}));
  assert.equal(ui['q-head'].textContent, 'This agent takes no questions');
  assert.equal(ui.diff.querySelectorAll('.q-ask').length, 0);
  take(talkOf([]));
  assert.equal(ui['q-head'].textContent, 'Ask about the whole change');
  assert.equal(ui.diff.querySelectorAll('.q-ask').length, 2);
  press(ui['q-head'], 'Ask about the whole change');
  assert.deepEqual(plain(state.pendingTarget), {scope: 'review'});
  take(talkOf([], {ended: 'stopped'}));
  assert.equal(ui.diff.querySelectorAll('.q-ask').length, 0);
});

function decisionPage() {
  const setup = talkPage();
  const {context, ui, state} = setup;
  const sent = [];
  ['counts', 'chip-comments', 'unsaved', 'discard', 'banner', 'banner-text', 'changes', 'approve', 'cancel', 'q-notice', 'dialog-title', 'dialog-body', 'dialog-acts', 'backdrop'].forEach(id => { ui[id] = new Element(); });
  const places = {header: new Element('header'), footer: new Element('footer')};
  context.document.body.append(places.header, places.footer);
  const find = context.document.querySelector;
  context.document.querySelector = selector => places[selector] || find(selector);
  Object.assign(state, {submitted: false, dialog: null});
  context.sendDecision = decision => sent.push([decision, plain(vm.runInContext('questionsAsComments()', context))]);
  vm.runInContext(['unresolvedThreads', 'resolvedThreads', 'renderFooter', 'hasTextInBox', 'approve', 'approveWithComments', 'approveNow', 'confirmApprove', 'requestChanges', 'cancelReview', 'openDialog', 'closeDialog'].map(pageFunction).join('\n'), context);
  const choose = name => ui['dialog-acts'].children.find(button => button.textContent === name).listeners.click();
  return {...setup, sent, choose, dialog: () => state.dialog && ui['dialog-title'].textContent + ' ' + ui['dialog-body'].textContent};
}

test('an approval with an open question asks first, and an answer ends that dialog', () => {
  const {context, take, sent, choose, dialog, ui} = decisionPage();
  take(talkOf([asked(1, 'given')]));
  assert.equal(ui.counts.textContent, '1 question waiting');
  context.approve();
  assert.equal(dialog(), '1 question has no answer yet If you approve now, you will not see the answer.');
  choose('Wait');
  assert.deepEqual(sent, []);
  context.approve();
  take(talkOf([asked(1, 'answered')]));
  assert.equal(dialog(), null);
  assert.deepEqual(sent, []);
  take(talkOf([asked(1, 'answered'), asked(2, 'given')]));
  context.approve();
  choose('Approve without it');
  assert.equal(sent.length, 1);
  assert.equal(sent[0][0], 'approve');
  take(talkOf([asked(1, 'answered')]));
  context.approve();
  assert.equal(sent.length, 2);
});

test('a changed file turns Approve off, also in a dialog that is open', () => {
  const {context, take, sent, dialog, ui, state} = decisionPage();
  take(talkOf([asked(1, 'given')]));
  context.approve();
  take(talkOf([asked(1, 'given')], {changed: true}));
  assert.equal(dialog(), null);
  assert.ok(ui.approve.disabled && !ui['q-notice'].hidden);
  assert.match(ui['q-notice'].textContent, /^The code changed after you opened this review\./);
  context.approve();
  context.approveNow();
  assert.deepEqual(sent, []);
  ui['q-notice'].querySelector('button').listeners.click();
  assert.match(ui['review-comment'].value, /^The code changed during the review\./);
  assert.equal(dialog(), 'Request changes? 1 comment and 1 question without an answer go to the agent. This review closes.');
  state.dialog = null;
  take(talkOf([], {changed: false}));
  assert.ok(!ui.approve.disabled && ui['q-notice'].hidden, 'the agent put the file back');
});

test('a request takes the open questions with it, at their lines', () => {
  const {context, take, sent, choose, dialog, state} = decisionPage();
  take(talkOf([asked(1, 'answered'), asked(2, 'given'), asked(3, 'waits', {about: {scope: 'part', id: 'fee', name: 'Fee'}}), asked(4, 'waits', {about: {scope: 'review'}})]));
  context.requestChanges();
  assert.equal(dialog(), 'Request changes? 3 questions without an answer go to the agent. This review closes.');
  choose('Back');
  assert.equal(sent.length, 0);
  context.requestChanges();
  choose('Request changes');
  assert.deepEqual(sent, [['request-changes', [{text: 'Question without an answer: Question 2', target: shopLine(2)},
    {text: 'Question without an answer about Fee: Question 3', target: {scope: 'review'}}, {text: 'Question without an answer: Question 4', target: {scope: 'review'}}]]]);
  take(talkOf([]));
  context.requestChanges();
  assert.equal(sent.length, 1, 'nothing to send');
});

test('a review that ended says how, only as far as the page knows', async () => {
  const late = 'The time limit of the review ended before the command could finish.';
  const cases = [
    ['stopped', {state: 'refused', reason: late}, /^This review is over, and nothing is approved\./, /over, and nothing is approved\. The time limit/],
    ['stopped', {state: 'unknown'}, /^This review is over, and nothing is approved\./, /command of your agent stopped/],
    ['cancelled', {state: 'recorded'}, /nothing is approved/, /cancelled or ran out of time\. Nothing is approved/],
    ['approve', {state: 'recorded'}, /^An approval was sent\. It counts after/, /over\. It was approved\./],
    ['approve', {state: 'refused', reason: 'The code changed while the review was open.'}, /^An approval was sent/, /did not count, so nothing is approved\. The code changed/],
    ['approve', {state: 'unknown'}, /^An approval was sent/, /cannot tell if it counts/],
    ['request-changes', {state: 'recorded'}, /^A request for changes was sent/, /over\. Changes were requested/],
    ['request-changes', {state: 'refused'}, /^A request for changes was sent/, /may not have the comments/],
    ['request-changes', {state: 'unknown'}, /^A request for changes was sent/, /cannot tell if your agent has it/],
    ['unknown', null, /did not hear how/, /did not hear how/],
  ];
  for (const [ended, outcome, first, then] of cases) {
    const {context, ui, settle} = decisionPage();
    let learn;
    context.fetch = async () => ({ok: true, json: async () => talkOf([], {ended})});
    context.askOutcome = () => outcome ? new Promise(resolve => { learn = () => resolve(outcome); }) : assert.fail('nobody knows it');
    const end = vm.runInContext('followQuestions()', context);
    await settle();
    assert.match(ui['q-notice'].textContent, first, ended);
    learn?.();
    await end;
    assert.match(ui['q-notice'].textContent, then, ended);
    assert.doesNotMatch(ui['q-notice'].textContent, /Somebody|another page/);
  }
});

test('a page that first looks after the end shows the end, with the answers', async () => {
  const {context, ui, cards} = decisionPage();
  context.askOutcome = async () => ({state: 'unknown'});
  context.fetch = async () => ({ok: true, json: async () => talkOf([asked(1, 'answered')], {ended: 'stopped', listens: false})});
  await vm.runInContext('followQuestions()', context);
  assert.ok(ui.approve.disabled && !ui['q-notice'].hidden);
  assert.match(cards()[0].textContent, /Answer 1/);
  const none = decisionPage();
  none.context.fetch = async () => ({ok: false, status: 404});
  await vm.runInContext('followQuestions()', none.context);
  assert.ok(none.ui.approve.disabled && !none.ui['q-notice'].hidden);
  assert.doesNotMatch(none.ui['q-head'].textContent, /takes no questions/, 'the page does not know that');
});

test('an answer that comes with the end is shown, and a decision that is maybe sent stays said until its result', async () => {
  const {take, context, said, cards} = decisionPage();
  take(talkOf([asked(1, 'given')]));
  take(talkOf([asked(1, 'answered')], {ended: 'approve'}));
  assert.match(said(), /The agent answered: Question 1/);
  assert.match(cards()[0].textContent, /New answer/);
  for (const [isUnsure, outcome, stays] of [[true, 'unknown', true], [true, 'recorded', false], [false, 'unknown', false]]) {
    const {context, state, said, settle} = decisionPage();
    let learn;
    Object.assign(context, {fetch: async () => ({ok: true, json: async () => talkOf([], {ended: 'approve'})}), askOutcome: () => new Promise(resolve => { learn = resolve; })});
    state.isUnsure = isUnsure;
    context.say('Look, then try again.', 'error');
    const end = vm.runInContext('followQuestions()', context);
    await settle();
    assert.equal(Boolean(said()), isUnsure);
    learn({state: outcome});
    await end;
    assert.equal(Boolean(said()), stays, outcome);
  }
});

test('the same change for two lines is accepted for one line at a time', () => {
  const {state, take, cards, press, ui} = talkPage();
  const change = 'Add a test.';
  const card = number => cards().find(one => one.dataset.question === String(number));
  take(talkOf([asked(1, 'answered', {change}), asked(2, 'answered', {change, about: shopLine(3)}), asked(3, 'answered', {change, about: {scope: 'review'}})]));
  press(card(1), 'Add to my comments');
  assert.match(card(1).textContent, /In your comments/);
  for (const other of [2, 3]) assert.match(card(other).textContent, /Add to my comments/);
  assert.deepEqual(plain(state.threads.map(({text, target}) => [text, target.start_line])), [[change, 2]]);
  ui['review-comment'].value = 'Fee: Add a test. Soon.';
  take(talkOf([asked(3, 'answered', {change, about: {scope: 'review'}})]));
  assert.match(card(3).textContent, /Add to my comments/, 'a part of another sentence is no comment');
  press(card(3), 'Add to my comments');
  assert.match(card(3).textContent, /In your comments/);
  assert.equal(ui['review-comment'].value, 'Fee: Add a test. Soon.\nAdd a test.');
});

test('typed words count also in a folded card and in another view', () => {
  const {context, take, cards} = talkPage();
  const isTyped = () => vm.runInContext('typedBoxes()', context).length > 0;
  take(talkOf([asked(1, 'answered')]));
  assert.equal(isTyped(), false);
  const field = cards()[0].querySelector('textarea');
  field.value = 'And five';
  field.listeners.input();
  cards()[0].querySelectorAll('button')[0].listeners.click();
  assert.equal(cards()[0].querySelector('textarea'), null);
  assert.equal(isTyped(), true);
  take(talkOf([]));
  assert.equal(isTyped(), false, 'a question that is gone holds nobody back');
});

test('a decision waits for a question that is typed under an answer', () => {
  const {context, take, sent, dialog, said, choose, ui, cards} = decisionPage();
  take(talkOf([asked(1, 'answered')]));
  const field = cards()[0].querySelector('textarea');
  field.value = 'And five';
  field.listeners.input();
  assert.deepEqual([ui.unsaved.hidden, ui.unsaved.textContent], [false, 'Your question is not saved until you ask it.']);
  for (const press of ['approve', 'requestChanges']) {
    cards()[0].querySelectorAll('button')[0].listeners.click();
    assert.equal(cards()[0].querySelector('textarea'), null, 'the card is folded');
    Object.assign(field, {focused: false, scrolled: false});
    context[press]();
    assert.deepEqual([sent.length, dialog()], [0, null], press);
    assert.equal(said(), 'Your question is not asked yet. Ask it or delete it, then decide.');
    assert.equal(cards()[0].querySelector('textarea'), field);
    assert.ok(field.focused && field.scrolled);
  }
  context.cancelReview();
  assert.match(dialog(), /1 question will be lost, and nothing is approved/);
  choose('Back');
  ui['review-comment'].value = 'Split this';
  context.cancelReview();
  assert.match(dialog(), /1 comment and 1 question will be lost/);
  choose('Back');
  field.value = '';
  field.listeners.input();
  assert.ok(ui.unsaved.hidden);
  context.requestChanges();
  assert.equal(sent.length, 1);
});

test('an answer ends the dialog of a request too', () => {
  const {context, take, sent, dialog, said} = decisionPage();
  take(talkOf([asked(1, 'given')]));
  context.requestChanges();
  assert.match(dialog(), /1 question without an answer goes to the agent/);
  take(talkOf([asked(1, 'answered')]));
  assert.equal(dialog(), null);
  assert.match(said(), /The agent answered/);
  assert.deepEqual(sent, []);
});

test('a review that ended takes no decision and no question', () => {
  for (const ended of ['stopped', 'cancelled', 'approve', 'request-changes', 'unknown']) {
    const {context, take, sent, ui, cards} = decisionPage();
    take(talkOf([asked(1, 'given')]));
    take(talkOf([asked(1, 'given')], {ended}));
    assert.ok(['approve', 'changes', 'cancel', 'review-comment'].every(id => ui[id].disabled), ended);
    context.approve();
    assert.deepEqual(sent, []);
    assert.match(cards()[0].textContent, ended === 'unknown' ? /No answer.*did not hear if the agent answered/ : /No answer.*The review ended before/);
  }
});

test('a page that lost senpai says so, and heals without waiting for news', async () => {
  const {context, take, cards} = talkPage();
  const seen = [];
  const texts = [];
  take(talkOf([asked(1, 'given')], {revision: 4}));
  context.setTimeout = resolve => { texts.push(cards()[0].textContent); if (resolve.name !== 'showQuestions') resolve(); return 0; };
  const answers = [() => { throw new TypeError('lost'); }, () => { throw new TypeError('lost'); }, () => ({ok: true, json: async () => talkOf([asked(1, 'given')], {revision: 4})}), () => ({ok: false, status: 404})];
  context.fetch = async url => { seen.push(url.split('/').pop()); return answers.shift()(); };
  await vm.runInContext('followQuestions()', context);
  assert.deepEqual(seen, ['questions?seen=4', 'questions?seen=4', 'questions', 'questions?seen=4']);
  assert.ok(texts.some(text => /Not connected.*cannot tell if the agent answered/.test(text)));
  assert.match(cards()[0].textContent, /No answer/);
  assert.equal(vm.runInContext('talk.data.ended', context), 'unknown');
});

function pullsPage(hash = '#/pulls', {hasMenuEntry = true} = {}) {
  const asked = [], numbers = [], nodes = [], listeners = [], page = {reloads: 0};
  const link = new Element('a');
  const work = pageOf('work.html');
  const part = name => work.match(new RegExp('(function|const) ' + name + '\\b[\\s\\S]*?\\n[}\\]];?\\n'))[0];
  const context = vm.createContext({URL, Date, JSON, Math, Number, Object, String, Set, Promise, encodeURIComponent, PHONE: false, BASE: '/', QUIET_MINUTES: 1440, shown: {}, location: {hash, reload: () => { page.reloads++; }},
    document: {createElement: tag => { const node = new Element(tag); nodes.push(node); return node; }, querySelector: () => hasMenuEntry ? link : null, addEventListener: (_, run) => listeners.push(run)},
    route: () => pageRoute(context.location.hash), app: new Element('div'), finish() {}, chevron: () => new Element('span'), folder: path => path.split('/').pop(), getSelection: () => '',
    draw: (host, parts) => host.replaceChildren(...parts.filter(Boolean)), showNumber: (entry, number) => { entry.querySelector('small'); numbers.push(number); }, DOMParser: class { parseFromString(tree) { return {body: tree}; } },
    ask: path => new Promise((answer, lose) => asked.push({path, lose, answer: (body, status = 200) => answer({status, body: JSON.stringify(body)})}))});
  vm.runInContext(['el', 'link', 'outside', 'heading', 'button', 'age', 'changedAgo'].map(part).join('') + pageOf('folders.js').match(/const many = .*\n/)[0] + pageOf('pulls.js'), context);
  const settle = () => new Promise(resolve => setTimeout(resolve));
  return Object.assign(page, {context, asked, numbers, nodes, settle, words: () => context.app.textContent, click: target => listeners.forEach(run => run({target})),
    open: async to => { context.location.hash = to; context.showPulls(to, true); await settle(); }});
}
const daysAgo = days => new Date(Date.now() - days * 86400000 - 60000).toISOString();
const shopPull = (number, days, more) => ({repository: 'ada/shop', number, title: 'Cups ' + number, head: 'count-cups', base: 'main', state: 'No review yet', bad: false, changed: daysAgo(days), ...more});

test('pull requests load when a person opens them and at no other time', async () => {
  const page = pullsPage();
  await page.open('#/pulls');
  assert.match(page.words(), /Loading from GitHub/);
  assert.deepEqual([page.asked.map(({path}) => path), page.numbers], [['pulls'], []], 'the menu has no number before the list');
  page.asked[0].answer({pulls: [shopPull(1, 1, {state: '1 check failed', bad: true}), shopPull(2, 40)], left: 0, unread: 0});
  await page.settle();
  assert.match(page.words(), /Cups 1shop #1count-cups → main.*yesterday.*more than 30 days1.*Cups 2/);
  assert.deepEqual(page.numbers, [1], 'the number leaves out what is folded');
  for (let tick = 0; tick < 3; tick++) page.context.app.querySelectorAll = () => [], page.context.showPulls('#/pulls', false);
  assert.equal(page.asked.length, 1, 'the refresh of the page asks nothing');
  page.click({closest: selector => selector.includes('pulls') && {}});
  assert.equal(page.asked.length, 2, 'a click on the open menu entry loads again');
  assert.match(page.words(), /Cups 1/, 'the old list stays until the new one is there');
});

test('a login that came after the page loads the page again, for the menu entry and the pictures', async () => {
  const page = pullsPage('#/pulls', {hasMenuEntry: false});
  await page.open('#/pulls');
  page.asked[0].answer({error: 'gh is not logged in.'}, 502);
  await page.settle();
  page.nodes.findLast(node => node.textContent === 'Try again').listeners.click();
  assert.deepEqual([page.reloads, page.asked.length], [1, 1]);
  await page.open('#/pulls');
  page.asked[1].answer({pulls: [shopPull(1, 1)], left: 0, unread: 0});
  await page.settle();
  assert.match(page.words(), /Cups 1/, 'a list without a menu entry is no endless loading');
});

test('what GitHub did not send is never shown as nothing', async () => {
  const page = pullsPage();
  const show = async (to, answer) => {
    await page.open(to);
    page.asked.at(-1).answer(answer);
    await page.settle();
    return page.words();
  };
  assert.match(await show('#/pulls', {pulls: [], left: 0, unread: 0}), /You have no open pull request/);
  assert.match(await show('#/pulls', {pulls: [], left: null, unread: 0}), /^(?!.*You have no open).*did not say how many/);
  assert.match(await show('#/pulls', {pulls: [], left: 0, unread: 2}), /^(?!.*You have no open).*did not let your login read 2 pull requests/);
  const one = {title: 'Cups', state: 'Open', repository: 'ada/shop', number: 1, head: 'cups', base: 'main', changed: daysAgo(1), files: 1, html: {childNodes: []}, url: 'https://github.com/ada/shop/pull/1',
    merge: {title: 'Can merge', lines: []}, conversation: [], conversationIsComplete: true, left: 0};
  assert.match(await show('#/pulls/ada/shop/1', one), /No comments yet/);
  assert.match(await show('#/pulls/ada/shop/1', {...one, conversationIsComplete: false}), /^(?!.*No comments yet).*did not send all the comments\. Read them on GitHub/);
});

test('backticks in a message of the service mark a command', () => {
  const [before, command, after] = pullsPage().context.commandsAsCode('Run `gh auth login`, then try again.');
  assert.deepEqual([before, command.tagName, command.textContent, after], ['Run ', 'CODE', 'gh auth login', ', then try again.']);
});

test('a late answer does not draw over another pull request', async () => {
  const page = pullsPage();
  await page.open('#/pulls/ada/shop/1');
  await page.open('#/pulls/ada/shop/2');
  assert.deepEqual(page.asked.map(({path}) => path), ['pulls/ada/shop/1', 'pulls/ada/shop/2']);
  page.asked[1].answer({error: 'GitHub did not find it. Run `gh auth status`.'}, 404);
  await page.settle();
  page.asked[0].answer({title: 'Late'});
  await page.settle();
  assert.match(page.words(), /ada\/shop #2GitHub did not find it\. Run gh auth status\.Try again/);
  assert.doesNotMatch(page.words(), /Late/);
  await page.open('#/pulls/ada/shop/3');
  page.asked[2].lose(new Error('lost'));
  await page.settle();
  assert.match(page.words(), /The senpai service did not answer/);
});

const html = (tag, attributes = {}, ...childNodes) => ({nodeType: 1, localName: tag, childNodes, getAttribute: name => attributes[name] ?? null});
const words = data => ({nodeType: 3, data});
const PRIVATE = 'https://private-user-images.githubusercontent.com/1/a.png?jwt=x';

test('a text of another person brings only the listed elements and attributes', () => {
  const page = pullsPage();
  const safe = (...nodes) => page.context.cleanForeignHtml({childNodes: nodes});
  const all = nodes => nodes.flatMap(node => typeof node === 'string' ? [] : [node, ...all(node.children || [])]).filter(node => node.tagName);
  const bad = ['script', 'style', 'iframe', 'object', 'embed', 'svg', 'math', 'template', 'form', 'button', 'link', 'meta', 'base', 'noscript', 'textarea', 'select'];
  assert.deepEqual(plain(safe(...bad.map(tag => html(tag, {src: 'x'}, words('bad'))))), []);
  const attacks = {onclick: 'x()', onerror: 'x()', style: 'position:fixed', id: 'detail', class: 'rail', name: 'x', srcdoc: 'x', 'data-place': 'you', formaction: 'x'};
  const [box] = safe(html('div', attacks, html('custom-box', attacks, html('p', attacks, words('Text'))), html('td', {...attacks, colspan: '2', rowspan: '1 x'})));
  assert.deepEqual(all([box]).map(node => [node.tagName, plain(node.attributes), node.className, node.id]), [['DIV', {}, '', undefined], ['P', {}, '', undefined], ['TD', {colspan: '2'}, '', undefined]]);
  assert.equal(box.textContent, 'Text');
  for (const href of ['javascript:x()', ' JavaScript:x()', 'java\nscript:x()', 'data:text/html,x', 'vbscript:x', 'file:///etc/passwd', '#top', '']) {
    assert.deepEqual(plain(safe(html('a', {href}, words('here')))), ['here'], href);
  }
  const [link] = safe(html('a', {href: '/ada/shop/issues/3', target: '_self', onclick: 'x()'}, words('#3')));
  assert.deepEqual([link.href, link.target, link.rel], ['https://github.com/ada/shop/issues/3', '_blank', 'noopener noreferrer']);
});

test('only a picture of GitHub loads, and a click enlarges it', () => {
  const page = pullsPage();
  const safe = (...nodes) => page.context.cleanForeignHtml({childNodes: nodes});
  const [shot] = safe(html('a', {href: PRIVATE}, html('img', {src: PRIVATE, alt: 'Cups', onerror: 'x()'})));
  assert.deepEqual([shot.tagName, shot.className, shot.children[0].src, shot.children[0].alt], ['BUTTON', 'shot', PRIVATE, 'Cups']);
  assert.equal(typeof shot.listeners.click, 'function');
  for (const src of ['https://example.com/a.png', 'http://user-images.githubusercontent.com/a.png', 'https://user-images.githubusercontent.com.example.com/a.png']) {
    const [link] = safe(html('img', {src, alt: 'Cups'}));
    assert.deepEqual([link.tagName, link.href, link.textContent], ['A', src, 'Picture: Cups'], src);
  }
  assert.deepEqual(plain(safe(html('img', {src: 'javascript:x()', alt: 'Cups'}), html('img', {src: 'https://github.githubassets.com/a.png', alt: ':cup:', class: 'emoji'}))), ['Cups', ':cup:']);
  new Element('p').append(shot);
  shot.children[0].listeners.error();
  const [lost] = page.nodes.filter(node => node.className === 'lost');
  assert.match(lost.textContent, /did not load\. Try again/);
});

test('the code page of a pull request takes no comment and no decision', () => {
  const page = pageOf('review-page.html');
  assert.equal(vm.runInNewContext(pageFunction('isClosed') + ';isClosed()', {boot: {readOnly: true}, state: {}}), true);
  assert.match(page, /\.read-only :is\(footer,#threads-panel,#comments-toggle,[^{]*\)\{display:none !important\}/);
  assert.deepEqual(plain(vm.runInNewContext(page.match(/const pullFromFragment = .*/)[0] + ';pullFromFragment("#ada/sh%2Dop/12")', {decoded: decodeURIComponent})), ['ada', 'sh-op', '12']);
  const left = data => vm.runInNewContext(pageFunction('filesLeftOut') + ';filesLeftOut(data)', {data, countOf: (number, name) => number + ' ' + name + (number === 1 ? '' : 's')});
  assert.equal(left({left: 0}), '');
  assert.match(left({left: 2}), /^2 more files are only on GitHub/);
  assert.match(left({left: null}), /did not say how many files changed/);
  assert.match(page, /if \(boot\.readOnly\) showPullRequest\(\);\nelse Promise\.all\(/);
});
