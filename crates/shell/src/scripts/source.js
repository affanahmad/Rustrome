// The document as it is now, without the highlights that "find in page" adds to it.
(() => {
  const overlay = window[Symbol.for("rustrome.find")]?.overlay;
  overlay?.remove();
  const doctype = document.doctype ? new XMLSerializer().serializeToString(document.doctype) + "\n" : "";
  const source = doctype + document.documentElement.outerHTML;
  if (overlay) document.documentElement.append(overlay);
  return source;
})()
