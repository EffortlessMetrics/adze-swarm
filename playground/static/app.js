"use strict";

const $ = id => document.getElementById(id);
const input = $("input");
const examples = [
  ["Operator precedence", "8 * 3 + 12 * 5", "good"],
  ["Left associativity", "10 + 20 + 30", "good"],
  ["Missing operand", "1 +", "bad"],
  ["Integer overflow", "2147483648", "value"],
];
let result = null;
let source = "";
// Textareas convert CR and CRLF to LF. Keep the file input through replay,
// inspection and resaving, until the user actually edits the text.
let original = null;
let offsets = new Map();
let selected = null;
let view = "diagram";
let zoom = 1;
let generation = 0;
let scheduled;
let toastTimer;
let saved = [];

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function icon(id) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const use = document.createElementNS(svg.namespaceURI, "use");
  use.setAttribute("href", "#" + id);
  svg.setAttribute("aria-hidden", "true");
  svg.append(use);
  return svg;
}

function toast(message) {
  clearTimeout(toastTimer);
  $("toast").textContent = message;
  toastTimer = setTimeout(() => { $("toast").textContent = ""; }, 3000);
}

async function request(path, body, method = "POST") {
  const response = await fetch("/api/" + path, body === undefined ? {} : {
    method,
    headers: { "Content-Type": "application/json" },
    body: body instanceof File ? body : JSON.stringify(body),
  });
  const json = response.headers.get("Content-Type")?.includes("application/json");
  const data = json ? await response.json() : await response.text();
  if (!response.ok) throw new Error(data?.error || data || "Request failed");
  return data;
}

// Document spans use UTF-8 bytes. A textarea indexes UTF-16 code units.
const encoder = new TextEncoder();
function byteOffsets(text) {
  const map = new Map([[0, 0]]);
  let bytes = 0, units = 0;
  let previous = "";
  for (const character of text) {
    bytes += encoder.encode(character).length;
    if (previous !== "\r" || character !== "\n") units += character.length;
    map.set(bytes, units);
    previous = character;
  }
  return map;
}

function slice(node) {
  return input.value.slice(offsets.get(node.start), offsets.get(node.end));
}

function syncEditor() {
  $("highlight").scrollTop = $("lines").scrollTop = input.scrollTop;
  $("highlight").scrollLeft = input.scrollLeft;
  let end = input.selectionStart;
  if (original !== null) {
    for (let i = 0; i < end; i++) {
      if (original[i] === "\r" && original[i + 1] === "\n") { end++; i++; }
    }
  }
  const before = (original ?? input.value).slice(0, end);
  const lines = before.split("\n");
  $("position").textContent = "Ln " + lines.length + ", Byte " + (encoder.encode(lines.at(-1)).length + 1);
}

function paint(start, end, problem = false) {
  const text = input.value;
  const mirror = $("highlight");
  mirror.replaceChildren();
  function append(target, chunk) {
    // Keep large pastes editable without making an element per symbol.
    if (text.length > 4096) return target.append(chunk);
    for (const part of chunk.split(/([+*])/)) {
      target.append(part === "+" || part === "*" ? element("b", part) : part);
    }
  }
  if (start === undefined || end === undefined || source !== (original ?? text)) {
    append(mirror, text);
  } else {
    append(mirror, text.slice(0, start));
    const mark = element("mark", undefined, problem ? "problem" : "");
    if (start === end) mark.classList.add("caret");
    else append(mark, text.slice(start, end));
    mirror.append(mark);
    append(mirror, text.slice(end));
  }
  mirror.append("\n");
  $("lines").textContent = text.split("\n").map((_, i) => i + 1).join("\n") + "\n";
  syncEditor();
}

function revealMark() {
  const mark = $("highlight").querySelector("mark");
  const rect = mark?.getClientRects()[0];
  if (!rect) return;
  const editor = input.getBoundingClientRect();
  if (rect.top < editor.top || rect.bottom > editor.bottom) input.scrollTop += rect.top - editor.top - 18;
  if (rect.left < editor.left || rect.left > editor.right - 10) input.scrollLeft += rect.left - editor.left - 12;
  syncEditor();
}

function selectNode(index) {
  selected = index;
  document.querySelectorAll("[data-node]").forEach(button => {
    button.setAttribute("aria-pressed", String(Number(button.dataset.node) === index));
  });
  const node = result.inspection.nodes[index];
  $("selection").replaceChildren(
    element("strong", node.kind || "Unnamed"),
    element("span", "Bytes " + node.start + ".." + node.end),
    element("code", slice(node) || "(empty)"),
  );
  paint(offsets.get(node.start), offsets.get(node.end), node.error || node.missing);
  revealMark();
}

// Only collapse grammar wrappers in the diagram. The record list and JSON
// retain each original occurrence, including operators and whitespace.
function expressionLayout(nodes, canvas) {
  const gap = canvas.clientWidth < 430 ? 86 : 103;
  const stack = [], vertices = [];
  for (const [index, node] of nodes.entries()) {
    while (stack.length && stack.at(-1).node.depth >= node.depth) stack.pop();
    const type = { "Expr_Add": "add", "Expr_Mul": "mul", "/\\d+/": "num" }[node.kind];
    if (!type) continue;
    const parent = stack.at(-1);
    const vertex = { index, type, node, y: 44 + stack.length * gap, children: [] };
    if (parent) parent.children.push(vertex);
    stack.push(vertex);
    vertices.push(vertex);
  }
  const leaves = vertices.filter(v => !v.children.length);
  const spacing = Math.max(88, Math.min(132, (canvas.clientWidth - 16) / Math.max(1, leaves.length) * 1.14));
  leaves.forEach((v, index) => { v.x = (.5 + index) * spacing; });
  for (const v of vertices.slice().reverse()) {
    if (v.children.length) v.x = (v.children[0].x + v.children.at(-1).x) / 2;
  }
  return { vertices, width: leaves.length * spacing, spacing, height: Math.max(0, ...vertices.map(v => v.y)) + 48 };
}

function drawDiagram() {
  if (!result || view !== "diagram") return;
  const canvas = $("canvas");
  const graph = $("diagram");
  const { vertices, width, height, spacing } = expressionLayout(result.inspection.nodes, canvas);
  graph.replaceChildren();
  $("zoom").hidden = !vertices.length;
  if (!vertices.length) {
    $("waiting").hidden = false;
    const open = element("button", "Inspect all nodes", "outline");
    open.onclick = () => showView("nodes");
    $("waiting").replaceChildren("No complete expression to draw.", open);
    return;
  }
  const fit = Math.max(.70, Math.min(1.12, (canvas.clientWidth - 16) / width, (canvas.clientHeight - 62) / height));
  const scale = fit * zoom;
  const w = Math.max(width * scale, canvas.clientWidth);
  const h = Math.max(height * scale + 58, canvas.clientHeight);
  const x = vertex => (w - width * scale) / 2 + vertex.x * scale;
  const y = vertex => (h - 48 - height * scale) / 2 + vertex.y * scale;
  Object.assign(graph.style, { width: w + "px", height: h + "px", fontSize: 15 * scale + "px" });
  $("scale").textContent = Math.round(zoom * 100) + "%";
  $("smaller").disabled = zoom <= .75;
  $("larger").disabled = zoom >= 2;
  const lines = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  lines.setAttribute("width", w);
  lines.setAttribute("height", h);
  lines.setAttribute("aria-hidden", "true");
  graph.append(lines);
  for (const v of vertices) {
    for (const child of v.children) {
      const path = document.createElementNS(lines.namespaceURI, "path");
      const mid = (y(v) + y(child)) / 2;
      path.setAttribute("d", `M${x(v)} ${y(v)} C${x(v)} ${mid + 18 * scale} ${x(child)} ${mid - 18 * scale} ${x(child)} ${y(child)}`);
      path.setAttribute("stroke", "#aeb5ce");
      path.setAttribute("stroke-width", 1.8);
      path.setAttribute("fill", "none");
      lines.append(path);
    }
    const number = v.type === "num";
    const button = element("button", undefined, "vertex " + v.type);
    button.dataset.node = v.index;
    button.setAttribute("aria-pressed", String(selected === v.index));
    const title = number ? slice(v.node) : v.type === "add" ? "Add" : "Multiply";
    if (number) button.append(element("span", title, "amount"));
    else button.append(element("span", v.type === "add" ? "+" : "×", "op"), title);
    button.setAttribute("aria-label", title + ", bytes " + v.node.start + " to " + v.node.end);
    button.title = (number ? title : v.node.kind) + " · " + v.node.start + ".." + v.node.end;
    Object.assign(button.style, {
      left: x(v) + "px", top: y(v) + "px",
      width: (number ? Math.min(spacing - 8, Math.max(80, title.length * 11 + 16)) : v.type === "add" ? 106 : 129) * scale + "px",
      height: (number ? 46 : 50) * scale + "px",
    });
    button.onclick = () => selectNode(v.index);
    graph.append(button);
  }
}

function centerRoot() {
  const root = $("diagram").querySelector(".vertex");
  if (root) $("canvas").scrollTo(root.offsetLeft - $("canvas").clientWidth / 2, 0);
}

function showNodes() {
  $("nodes").replaceChildren();
  for (const [index, node] of result.inspection.nodes.entries()) {
    const row = element("button", undefined, "node");
    row.setAttribute("aria-pressed", String(selected === index));
    row.dataset.node = index;
    row.style.paddingLeft = (10 + Math.min(12, node.depth) * 13) + "px";
    const flags = ["extra", "missing", "error"].filter(name => node[name]).join(" ");
    const label = (node.field ? node.field + " · " : "") + (node.kind || "Unnamed") + " " + flags;
    row.append(element("span", label), element("small", node.start + ".." + node.end));
    row.onclick = () => selectNode(index);
    $("nodes").append(row);
  }
}

function textOutput() {
  return view === "json" ? JSON.stringify(result, null, 2) : view === "rust"
    ? result.inspection.typed : result.tree;
}

function showView(next) {
  view = next;
  document.querySelectorAll("[data-view]").forEach(b => b.setAttribute("aria-pressed", String(b.dataset.view === view)));
  $("canvas").hidden = $("zoom").hidden = !result || view !== "diagram";
  $("nodes").hidden = !result || view !== "nodes";
  $("text-output").hidden = !result || !["rust", "json"].includes(view);
  $("waiting").hidden = !!result;
  $("copy-output").disabled = !result || !textOutput();
  $("copy-output").title = view === "json" ? "Copy JSON" : view === "rust" ? "Copy Rust value" : "Copy S-expression";
  $("copy-output").setAttribute("aria-label", $("copy-output").title);
  if (!result) return;
  if (selected === null) {
    $("selection").textContent = !result.success ? "Select a diagnostic to locate it in the expression."
      : view === "json" ? "The response includes byte ranges and the selected tree."
      : view === "rust" ? "The generated parser extracts this Rust value from the document."
      : "Select a node to highlight its source.";
  }
  if (view === "diagram") { drawDiagram(); centerRoot(); }
  if (view === "nodes") showNodes();
  if (!$("text-output").hidden) {
    $("text-output").textContent = textOutput() || "No Rust value. Correct the expression first.";
    $("text-output").scrollTo(0, 0);
  }
}

function showProblems(errors) {
  $("problems").replaceChildren();
  $("problems").hidden = !errors.length;
  for (const error of errors) {
    const end = error.offset + error.length;
    const button = element("button");
    button.append(element("strong", `Line ${error.line}, byte ${error.column} · bytes ${error.offset}..${end}`), error.message);
    button.onclick = () => {
      selected = null;
      document.querySelectorAll("[data-node]").forEach(node => node.setAttribute("aria-pressed", "false"));
      $("selection").textContent = "Diagnostic · Bytes " + error.offset + ".." + end;
      input.focus();
      input.setSelectionRange(offsets.get(error.offset), offsets.get(end));
      paint(offsets.get(error.offset), offsets.get(end), true);
      revealMark();
    };
    $("problems").append(button);
  }
  if (errors.length) {
    const first = errors[0];
    paint(offsets.get(first.offset), offsets.get(first.offset + first.length), true);
  }
}

function invalidate(message = "Edited") {
  generation++;
  clearTimeout(scheduled);
  result = selected = null;
  $("save-test").disabled = true;
  $("state").className = "";
  $("state").textContent = message;
  $("node-count").textContent = "";
  $("timing").hidden = true;
  $("selection").replaceChildren();
  $("diagram").replaceChildren();
  $("nodes").replaceChildren();
  $("text-output").replaceChildren();
  $("waiting").textContent = message === "Edited" ? "Parse to inspect the current expression." : message;
  showProblems([]);
  showView(view);
  paint();
}

async function parse() {
  invalidate("Parsing…");
  const token = generation;
  const submitted = original ?? input.value;
  try {
    if (encoder.encode(submitted).length > 4096) throw new Error("Use at most 4096 UTF-8 bytes per playground expression.");
    const response = await request("parse", { input: submitted });
    if (generation !== token) return;
    result = response;
    source = submitted;
    offsets = byteOffsets(source);
    const { inspection, success, errors, timing } = result;
    $("state").textContent = success ? "✓ Parsed" : inspection.outcome === "complete" ? "Value error" : "Syntax error";
    $("state").className = success ? "good" : "problem";
    $("node-count").textContent = inspection.nodes.length + " syntax nodes";
    $("timing").hidden = timing.total_ms === undefined;
    $("ms").textContent = timing.total_ms?.toFixed(2) + " ms";
    $("save-test").disabled = false;
    zoom = 1;
    showView(view);
    showProblems(errors);
  } catch (error) {
    if (generation !== token) return;
    invalidate("Unavailable");
    $("state").className = "problem";
    $("waiting").textContent = error.message;
  }
}

function loadSource(text) {
  input.value = text;
  original = input.value === text ? null : text;
  $("line-endings").hidden = original === null;
  input.setSelectionRange(0, 0);
  input.scrollTo(0, 0);
  parse();
}

function showLibrary(which) {
  document.querySelectorAll("[data-library]").forEach(b => b.setAttribute("aria-pressed", String(b.dataset.library === which)));
  $("examples").hidden = which !== "examples";
  $("tests").hidden = which !== "tests";
  $("test-status").hidden = which !== "tests";
}

function caseRow(name, text, status) {
  const row = element("div", undefined, "row");
  const button = element("button", undefined, "case");
  button.append(element("i", undefined, status), element("span", name), element("code", text || "(empty)"), icon("arrow"));
  button.onclick = () => loadSource(text);
  button.title = name + " · Load expression";
  row.append(button);
  return row;
}

function testStatus(message, failed = false) {
  $("test-status").textContent = message;
  $("test-status").className = failed ? "problem" : "";
}

function renderTests(reports) {
  $("test-list").replaceChildren();
  $("count").textContent = saved.length;
  $("run").disabled = !saved.length;
  if (!saved.length) {
    $("test-list").append(element("p", "Save an expression to check its outcome and tree again. Tests are kept until the local server stops.", "empty"));
  }
  for (const [index, test] of saved.entries()) {
    const report = reports?.[index];
    const verdict = report ? (report.passed ? "Passed" : "Failed") : "";
    const row = caseRow(test.name, test.input, report ? (report.passed ? "good" : "bad") : "");
    if (verdict) {
      const tag = element("strong", verdict, report.passed ? "passed" : "failed");
      row.querySelector("code").replaceWith(tag);
    }
    const remove = element("button", undefined, "quiet icon");
    remove.append(icon("close"));
    remove.title = "Remove " + test.name;
    remove.setAttribute("aria-label", remove.title);
    remove.onclick = async () => {
      if (!confirm("Remove “" + test.name + "” from this session?")) return;
      try {
        await request("test", {name: test.name}, "DELETE");
        await refreshTests();
      } catch (error) { testStatus(error.message, true); }
    };
    row.append(remove);
    $("test-list").append(row);
  }
}

let suiteRequest = 0;
async function refreshTests(run = false) {
  const token = ++suiteRequest;
  // Old verdicts do not describe a new run, especially if the server stops.
  renderTests();
  testStatus(run ? "Running tests…" : "Loading tests…");
  try {
    const data = await request(run ? "tests" : "export");
    if (token !== suiteRequest) return;
    saved = run ? data.map(report => report.test) : data.test_cases;
    renderTests(run ? data : null);
    if (run && data.length) {
      const failed = data.filter(report => !report.passed);
      const message = failed.length ? " · " + failed.map(report => report.test.name + " — " + report.mismatch).join(" · ") : "";
      testStatus(`${data.length - failed.length} passed, ${failed.length} failed${message}`, failed.length > 0);
    } else testStatus("");
    return true;
  } catch (error) {
    if (token === suiteRequest) testStatus(error.message, true);
    return false;
  }
}

$("save-test").onclick = () => {
  if (!result) return;
  $("case-name").value = "";
  $("expectation").textContent = "Expect " + (result.success ? "successful extraction" : "a failure") + " and the same selected tree.";
  $("save-error").textContent = "";
  $("save-dialog").showModal();
};
$("save-form").onsubmit = async event => {
  event.preventDefault();
  if (!result) return;
  const save = event.submitter || $("save-form").querySelector(".primary");
  save.disabled = true;
  try {
    await request("test", {
      name: $("case-name").value.trim(), input: source,
      should_pass: result.success, expected_tree: result.tree,
    });
    $("save-dialog").close();
    showLibrary("tests");
    await refreshTests();
  } catch (error) {
    $("save-error").textContent = error.message;
  } finally { save.disabled = false; }
};

$("run").onclick = () => refreshTests(true);
$("import").onclick = () => $("file").click();
$("file").onchange = async () => {
  const file = $("file").files[0];
  if (!file) return;
  $("file").value = "";
  try {
    if (!confirm("Replace the current saved tests with the tests in " + file.name + "?")) return;
    // Let the Rust suite reader validate original bytes, including duplicate keys.
    await request("import", file);
    if (await refreshTests()) toast("Imported " + saved.length + " tests");
  } catch (error) { testStatus(error.message, true); }
};

$("guide").onclick = () => {
  $("help-title").textContent = "Playground guide";
  $("guide-text").hidden = false;
  $("grammar-code").hidden = true;
  $("help").showModal();
};
$("grammar").onclick = async () => {
  $("help-title").textContent = "Bundled grammar · Rust";
  $("guide-text").hidden = true;
  $("grammar-code").hidden = false;
  $("grammar-code").textContent = "Loading…";
  $("help").showModal();
  try { $("grammar-code").textContent = await request("grammar"); }
  catch (error) { $("grammar-code").textContent = error.message; }
};

$("copy-output").onclick = async () => {
  try {
    await navigator.clipboard.writeText(textOutput());
    toast("Copied " + $("copy-output").title.slice(5));
  } catch {
    toast("Copy unavailable. Select text in the JSON view to copy it manually.");
  }
};
$("smaller").onclick = () => { zoom = Math.max(.75, zoom - .25); drawDiagram(); };
$("larger").onclick = () => { zoom = Math.min(2, zoom + .25); drawDiagram(); };
$("fit-tree").onclick = () => { zoom = 1; drawDiagram(); centerRoot(); };
$("live").onchange = () => {
  if ($("live").checked && !result) parse();
  else if (!$("live").checked && scheduled) clearTimeout(scheduled);
};
$("reset-source").onclick = () => loadSource(examples[0][1]);
$("parse").onclick = parse;
input.addEventListener("input", () => {
  original = null;
  $("line-endings").hidden = true;
  invalidate();
  if ($("live").checked) scheduled = setTimeout(parse, 220);
});
input.addEventListener("scroll", syncEditor);
document.addEventListener("selectionchange", syncEditor);
input.addEventListener("keydown", event => {
  if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
    event.preventDefault();
    parse();
  }
});
for (const [name, text, state] of examples) $("examples").append(caseRow(name, text, state));
document.querySelectorAll("[data-close]").forEach(b => b.onclick = () => b.closest("dialog").close());
document.querySelectorAll("[data-view]").forEach(b => b.onclick = () => showView(b.dataset.view));
document.querySelectorAll("[data-library]").forEach(b => b.onclick = () => showLibrary(b.dataset.library));
new ResizeObserver(drawDiagram).observe($("canvas"));
if (/Mac|iPhone|iPad/.test(navigator.platform)) document.querySelector("#parse kbd").textContent = "⌘ ↵";
showLibrary("examples");
refreshTests();
parse();
