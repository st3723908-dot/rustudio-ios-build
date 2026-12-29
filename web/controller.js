(() => {
  "use strict";

  // Progressive enhancement for console / Bluetooth controllers. The existing
  // Studio UI continues to work with keyboard, mouse and touch unchanged.
  const KEY_MAP = new Map([
    [0, "Enter"],       // A / Cross: activate
    [1, "Escape"],      // B / Circle: back
    [2, "CTRL+Z"],      // X / Square: undo
    [3, "CTRL+Y"],      // Y / Triangle: redo
    [8, "Tab"],         // View / Create: cycle focus
    [9, "Escape"],      // Menu / Options: close or back
  ]);
  const previous = new Set();
  let connectedIndex = -1;
  let indicator = null;
  let frame = 0;

  const isTextEntry = () => {
    const el = document.activeElement;
    if (!el) return false;
    const tag = String(el.tagName || "").toLowerCase();
    return tag === "textarea" || tag === "input" || el.isContentEditable;
  };

  const canvas = () => document.getElementById("rustudio_canvas");

  const emit = (chord, type) => {
    const cv = canvas();
    if (!cv) return;
    const parts = chord.split("+");
    const ctrl = parts.length > 1 && parts[0] === "CTRL";
    const key = parts[parts.length - 1];
    const code = key.length === 1 ? "Key" + key.toUpperCase() : key;
    cv.dispatchEvent(new KeyboardEvent(type, {
      key: key.length === 1 ? key.toLowerCase() : key,
      code,
      ctrlKey: ctrl,
      bubbles: true,
      cancelable: true,
      composed: true
    }));
  };

  const syncKeys = (next) => {
    for (const key of previous) {
      if (!next.has(key)) emit(key, "keyup");
    }
    for (const key of next) {
      if (!previous.has(key)) emit(key, "keydown");
    }
    previous.clear();
    for (const key of next) previous.add(key);
  };

  const makeIndicator = () => {
    if (indicator || !document.body) return;
    indicator = document.createElement("div");
    indicator.id = "larpstudio_controller_status";
    indicator.textContent = "CONTROLLER CONNECTED";
    Object.assign(indicator.style, {
      position: "fixed",
      right: "12px",
      top: "12px",
      zIndex: "99999",
      padding: "7px 10px",
      border: "1px solid rgba(100,220,255,.35)",
      borderRadius: "8px",
      background: "rgba(15,22,31,.88)",
      color: "#b9efff",
      font: "600 10px/1.2 system-ui,sans-serif",
      letterSpacing: ".08em",
      pointerEvents: "none",
      opacity: "0",
      transition: "opacity .15s ease"
    });
    document.body.appendChild(indicator);
  };

  const updateIndicator = (connected) => {
    makeIndicator();
    if (indicator) indicator.style.opacity = connected ? "1" : "0";
    document.documentElement.dataset.controllerConnected = connected ? "true" : "false";
  };

  const poll = () => {
    frame = 0;
    if (document.visibilityState !== "visible") {
      syncKeys(new Set());
      frame = requestAnimationFrame(poll);
      return;
    }

    let pad = null;
    if (navigator.getGamepads) {
      const pads = navigator.getGamepads();
      if (connectedIndex >= 0 && pads[connectedIndex] && pads[connectedIndex].connected) {
        pad = pads[connectedIndex];
      }
      if (!pad) {
        for (let i = 0; i < pads.length; i++) {
          if (pads[i] && pads[i].connected) {
            pad = pads[i];
            connectedIndex = i;
            break;
          }
        }
      }
    }

    if (!pad) {
      connectedIndex = -1;
      updateIndicator(false);
      syncKeys(new Set());
    } else {
      updateIndicator(true);
      const next = new Set();
      if (!isTextEntry()) {
        for (const [buttonIndex, chord] of KEY_MAP) {
          if (pad.buttons[buttonIndex] && pad.buttons[buttonIndex].pressed) next.add(chord);
        }

        const axisX = pad.axes[0] || 0;
        const axisY = pad.axes[1] || 0;
        const deadzone = 0.32;
        if (axisX < -deadzone) next.add("a");
        if (axisX > deadzone) next.add("d");
        if (axisY < -deadzone) next.add("w");
        if (axisY > deadzone) next.add("s");

        if (pad.buttons[12] && pad.buttons[12].pressed) next.add("ArrowUp");
        if (pad.buttons[13] && pad.buttons[13].pressed) next.add("ArrowDown");
        if (pad.buttons[14] && pad.buttons[14].pressed) next.add("ArrowLeft");
        if (pad.buttons[15] && pad.buttons[15].pressed) next.add("ArrowRight");
      }
      syncKeys(next);
    }

    frame = requestAnimationFrame(poll);
  };

  const start = () => {
    makeIndicator();
    if (!frame) frame = requestAnimationFrame(poll);
  };
  window.addEventListener("gamepadconnected", (event) => {
    connectedIndex = event.gamepad.index;
    updateIndicator(true);
    start();
  });
  window.addEventListener("gamepaddisconnected", (event) => {
    if (event.gamepad.index === connectedIndex) {
      connectedIndex = -1;
      syncKeys(new Set());
      updateIndicator(false);
    }
  });
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") start();
    else syncKeys(new Set());
  });
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start, { once: true });
  } else {
    start();
  }
})();
