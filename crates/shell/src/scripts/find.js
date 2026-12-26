// Find in page. Servo has no built-in search, so this walks the page's text and draws
// highlights in an overlay.
//
// Servo cannot yet tell where a part of a text node is on screen. To find out, matches are
// wrapped in elements for a moment. The original nodes are back before the page's own
// scripts get to run again.
//
// Evaluates to [current match (from 1), number of matches].
((query, step) => {
  const KEY = Symbol.for("rustrome.find");
  const LIMIT = 1000;
  const previous = window[KEY];
  previous?.overlay.remove();
  delete window[KEY];
  if (!query || !document.body) return [0, 0];

  const folded = query.toLowerCase();
  const skipped = new Set(["SCRIPT", "STYLE", "NOSCRIPT", "TEXTAREA", "TEMPLATE", "TITLE", "OPTION"]);
  const inline = new Set(["inline", "contents"]);
  const displays = new Map();
  const visible = (element) => {
    if (!displays.has(element)) {
      const style = getComputedStyle(element);
      displays.set(element, {
        shown: style.visibility === "visible" && style.display !== "none",
        inline: inline.has(style.display),
      });
    }
    return displays.get(element);
  };
  // Text in the same block forms one line, even when <b> or <a> splits it up.
  const block = (element) => {
    while (element.parentElement && visible(element).inline) element = element.parentElement;
    return element;
  };

  const matches = [];
  let run = [];
  let runBlock = null;
  const finishRun = () => {
    const text = run.map((node) => node.data.toLowerCase()).join("");
    // Lower case can be longer than the original ("İ"), which would shift the offsets.
    const aligned = text.length === run.reduce((sum, node) => sum + node.data.length, 0);
    let index = aligned ? text.indexOf(folded) : -1;
    while (index !== -1 && matches.length < LIMIT) {
      const parts = [];
      let offset = 0;
      for (const node of run) {
        const start = Math.max(index - offset, 0);
        const end = Math.min(index + folded.length - offset, node.data.length);
        if (start < end) parts.push({ node, start, end });
        offset += node.data.length;
      }
      matches.push({ parts, marks: [] });
      index = text.indexOf(folded, index + folded.length);
    }
    run = [];
  };
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walker.nextNode() && matches.length < LIMIT) {
    const node = walker.currentNode;
    const parent = node.parentElement;
    if (!parent || skipped.has(parent.tagName) || !visible(parent).shown) continue;
    const container = block(parent);
    if (container !== runBlock) finishRun();
    runBlock = container;
    run.push(node);
  }
  finishRun();
  if (!matches.length) return [0, 0];

  const element = () => {
    const element = document.createElement("rustrome-find");
    element.style.cssText = "all:unset";
    return element;
  };
  const wrappers = new Map();
  for (const match of matches) {
    for (const { node, start, end } of match.parts) {
      if (!wrappers.has(node)) wrappers.set(node, { wrapper: element(), end: 0 });
      const entry = wrappers.get(node);
      const mark = element();
      mark.textContent = node.data.slice(start, end);
      entry.wrapper.append(node.data.slice(entry.end, start), mark);
      entry.end = end;
      match.marks.push(mark);
    }
  }
  for (const [node, { wrapper, end }] of wrappers) {
    wrapper.append(node.data.slice(end));
    node.replaceWith(wrapper);
  }

  let current;
  let found = [];
  const boxes = (match) => match.marks.flatMap((mark) => [...mark.getClientRects()]);
  const overlay = document.createElement("div");
  try {
    found = matches.filter((match) => boxes(match).some((box) => box.width && box.height));
    if (!found.length) return [0, 0];
    if (previous && previous.query === query) {
      current = (previous.current + step + found.length) % found.length;
    } else {
      // Start with the first match that is on screen or below it, as people expect.
      current = Math.max(0, found.findIndex((match) => boxes(match)[0].bottom >= 0));
    }
    const first = boxes(found[current])[0];
    if (first.top < 0 || first.bottom > innerHeight || first.left < 0 || first.right > innerWidth) {
      found[current].marks[0].scrollIntoView({ block: "center" });
    }

    overlay.setAttribute("aria-hidden", "true");
    overlay.style.cssText = "all:initial;position:absolute;left:0;top:0;width:0;height:0;z-index:2147483647;pointer-events:none";
    document.documentElement.append(overlay);
    const origin = overlay.getBoundingClientRect();
    const highlights = found.flatMap((match, index) => boxes(match).map((box) => {
      const color = index === current ? "rgba(255,150,50,.6)" : "rgba(255,235,0,.45)";
      const highlight = document.createElement("div");
      highlight.style.cssText = `all:initial;position:absolute;pointer-events:none;border-radius:2px;background:${color};` +
        `left:${box.left - origin.left}px;top:${box.top - origin.top}px;width:${box.width}px;height:${box.height}px`;
      return highlight;
    }));
    overlay.append(...highlights);
  } finally {
    for (const [node, { wrapper }] of wrappers) wrapper.replaceWith(node);
  }
  window[KEY] = { query, current, overlay };
  return [current + 1, found.length];
})
