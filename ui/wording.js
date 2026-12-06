// Words that differ between Windows, macOS and Linux.
//
// The screens are written in the Windows wording. Wherever a piece of text
// names the computer or the system, app.js passes it through osText(). On Windows
// osText hands the text back exactly as it was given. On a Mac or on Linux it
// swaps in that system's wording from the two tables below.
//
// osText is only ever given text written in this app, never a file name, a folder
// name or anything else that belongs to the person, so their names are never
// changed.
//
// The Rust side has its own copy of these words in src-tauri/src/wording.rs.

(function (global) {
  "use strict";

  // Which system the screens are running on. The screen tests set
  // __SYNCHOPPER_OS before this file loads.
  function detect() {
    if (typeof global.__SYNCHOPPER_OS === "string") return global.__SYNCHOPPER_OS;
    var ua = (global.navigator && global.navigator.userAgent) || "";
    if (/Windows/.test(ua)) return "windows";
    if (/Macintosh|Mac OS X/.test(ua)) return "mac";
    if (/Linux|X11/.test(ua)) return "linux";
    return "windows";
  }

  var OS = detect();
  var COLUMN = OS === "mac" ? 1 : OS === "linux" ? 2 : 0;

  // Whole pieces of text that say something different, not just a different
  // word. Each row: Windows, Mac, Linux. The first column must match the text
  // in app.js or index.html exactly.
  var LINES = [
    [
      "This PC blocked SyncHopper's sync engine, so nothing can sync right now.",
      "This Mac blocked SyncHopper's sync engine, so nothing can sync right now.",
      "This computer would not run SyncHopper's sync engine, so nothing can sync right now.",
    ],
    ["Open in the tray when you sign in.", "Open in the menu bar when you log in.", "Open in the background when you sign in."],
    ["SyncHopper in the right-click menu", "SyncHopper in Finder's Quick Actions", "SyncHopper in the right-click menu"],
    [
      "This PC blocked SyncHopper's sync engine.",
      "This Mac blocked SyncHopper's sync engine.",
      "This computer would not run SyncHopper's sync engine.",
    ],
  ];

  // Words and phrases swapped inside any text given to osText. Each row: Windows,
  // Mac, Linux. Longer phrases come before the shorter ones they contain.
  var WORDS = [
    ["Start with Windows and the right-click menu", "Open at login and Quick Actions", "Start when you sign in and the right-click menu"],
    ["Open quietly in the tray when you sign in", "Open quietly in the menu bar when you log in", "Open quietly in the background when you sign in"],
    ["The PC folder", "The folder on this Mac", "The folder on this computer"],
    ["This PC", "This Mac", "This computer"],
    ["this PC", "this Mac", "this computer"],
    ["your PC", "your Mac", "your computer"],
    ["File Explorer", "Finder", "your file manager"],
    ["Start with Windows", "Open at login", "Start when you sign in"],
    ["in the tray", "in the menu bar", "in the tray"],
    ["a drive letter", "a drive in Finder", "a drive in your file manager"],
    ["the right-click menu", "Finder's Quick Actions", "your file manager's right-click menu"],
    ["the Recycle Bin", "the Trash", "the Trash"],
  ];

  function wording(text, column) {
    if (column === 0 || typeof text !== "string") return text;
    for (var i = 0; i < LINES.length; i++) {
      if (LINES[i][0] === text) return LINES[i][column];
    }
    // One pass from left to right, so words that were swapped in are never
    // looked at again.
    var out = "";
    var i = 0;
    while (i < text.length) {
      var hit = -1;
      for (var j = 0; j < WORDS.length; j++) {
        if (text.startsWith(WORDS[j][0], i)) {
          hit = j;
          break;
        }
      }
      if (hit === -1) {
        out += text.charAt(i);
        i += 1;
      } else {
        out += WORDS[hit][column];
        i += WORDS[hit][0].length;
      }
    }
    return out;
  }

  function osText(text) {
    return wording(text, COLUMN);
  }

  // The text that is written straight into index.html. This runs once, before
  // app.js has put anything on the page, so everything it sees is the app's
  // own text. On Windows it does nothing.
  function applyToPage(root) {
    if (COLUMN === 0 || !root) return;
    var walker = global.document.createTreeWalker(root, global.NodeFilter.SHOW_TEXT);
    var nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    nodes.forEach(function (node) {
      var parent = node.parentNode && node.parentNode.nodeName;
      if (parent === "SCRIPT" || parent === "STYLE") return;
      var text = node.nodeValue;
      var trimmed = text.trim();
      if (!trimmed) return;
      var changed = osText(trimmed);
      if (changed !== trimmed) node.nodeValue = text.split(trimmed).join(changed);
    });
    ["title", "placeholder", "aria-label"].forEach(function (name) {
      Array.prototype.forEach.call(root.querySelectorAll("[" + name + "]"), function (el) {
        var value = el.getAttribute(name);
        var changed = osText(value);
        if (changed !== value) el.setAttribute(name, changed);
      });
    });
  }

  global.osText = osText;
  global.SYNCHOPPER_OS = OS;
  global.SYNCHOPPER_WORDING = { wording: wording, lines: LINES, words: WORDS };
  if (global.document && global.document.body) applyToPage(global.document.body);
})(window);
