// Servo opens a <select> menu on mousedown, and closes it again when the element receives
// focus from that same click. Moving the focus first keeps the menu open.
addEventListener("mousedown", (event) => {
  const select = event.composedPath().find((node) => node instanceof HTMLSelectElement);
  if (select && !select.disabled && document.activeElement !== select) {
    select.focus({ preventScroll: true });
  }
}, true);
