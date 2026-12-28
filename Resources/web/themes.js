// The waterfall's color themes. Plain data and arithmetic: app.js draws with them, Tests/web checks them.
"use strict";

const wfHex = (s) => s.split(" ").map((c) => [0, 2, 4].map((i) => parseInt(c.slice(i, i + 2), 16)));
const wfMix = (a, b, t) => a.map((v, i) => Math.round(v + (b[i] - v) * t));

// Each theme is a list of [level, color]: level 0 is quiet, about 0.2 is band noise, 1 is the strongest signal.
const WF_THEMES = (() => {
  const editor = (id, name, group, colors) => {
    const [back, a, b, c, text] = wfHex(colors);
    return { id, name, group, stops: [[0, back], [0.22, wfMix(back, a, 0.13)], [0.38, wfMix(back, a, 0.42)], [0.52, a], [0.66, b], [0.82, c], [1, text]] };
  };
  const night = (name, color) => {
    const [c] = wfHex(color), step = (n) => c.map((v) => Math.floor((v * n) / 255));
    return { id: `night-${name}`, name: `Night (${name})`, group: "Night", stops: [[0, [0, 0, 0]], [0.2, step(40)], [0.45, step(130)], [1, c]] };
  };
  const mono = (name, colors) => {
    const [back, text] = wfHex(colors);
    return { id: `mono-${name.toLowerCase()}`, name: `Mono ${name}`, group: "Mono", stops: [[0, back], [0.2, wfMix(back, text, 0.06)], [1, text]] };
  };
  const wsjtx = (name, colors) => ({ id: `wsjtx-${name.toLowerCase()}`, name: `WSJT-X ${name}`, group: "WSJT-X",
    stops: wfHex(colors).map((c, i, all) => [i / (all.length - 1), c]) });
  return [
    { id: "classic", name: "Classic", group: "QSO Studio",
      stops: [[0, [0, 0, 25.5]], [0.22, [5.1, 25.5, 158.1]], [0.42, [25.5, 76.5, 255]], [0.58, [216.75, 224.4, 51]], [0.78, [255, 178.5, 0]], [1, [255, 38.25, 0]]] },
    // The shack dashboard's themes. The code editors' schemes are theirs: background, three colors, text.
    editor("shack", "Shack", "Dark", "103239 4be37a cddd9f ffd700 f1f5ec"),
    editor("monokai", "Monokai", "Dark", "1e1f1c ae81ff 66d9ef e6db74 f8f8f2"),
    editor("gruvbox", "Gruvbox", "Dark", "1d2021 d3869b 8ec07c fabd2f ebdbb2"),
    editor("xcode-midnight", "Xcode Midnight", "Dark", "000000 db42a8 786dff 00a0ff ffffff"),
    editor("nord", "Nord", "Dark", "272c36 b793b0 88c0d0 ebcb8b eceff4"),
    editor("one-dark", "One Dark", "Dark", "21252b c678dd 56b6c2 61afef dcdfe4"),
    editor("dracula", "Dracula", "Dark", "21222c bd93f9 ff79c6 8be9fd f8f8f2"),
    editor("solarized-dark", "Solarized Dark", "Dark", "00212b de66a0 3c97d6 2aa198 eee8d5"),
    editor("sunburst", "Sunburst", "Dark", "000000 9b859d e28964 89bdff f8f8f8"),
    editor("tokyo-night", "Tokyo Night", "Dark", "16161e ff9e64 9ece6a 7dcfff c0caf5"),
    editor("catppuccin-mocha", "Catppuccin Mocha", "Dark", "181825 89dceb f5c2e7 f9e2af cdd6f4"),
    editor("contrast", "High contrast", "Dark", "000000 ffa54d 4dff7c ffe600 ffffff"),
    editor("shack-light", "Shack Light", "Light", "e3ebe4 876100 ac4908 2c6e49 103239"),
    editor("one-light", "One Light", "Light", "eaeaeb 016f9e 3462c6 a626a4 383a42"),
    editor("github-light", "GitHub Light", "Light", "f0f3f6 0969da 7f4edb 0550ae 1f2328"),
    editor("catppuccin-latte", "Catppuccin Latte", "Light", "e6e9ef 8538ea 964c82 036d97 474a63"),
    editor("solarized-light", "Solarized Light", "Light", "eee8d5 1d716a 1d6aa0 b52e70 2f454d"),
    editor("gruvbox-light", "Gruvbox Light", "Light", "ebdbb2 82550e 37674a 8f3f71 3c3836"),
    // Bourne Again RadioFoundry's Night themes: one color on black, and its Mono themes: a background and a text color.
    night("red", "ff0000"),
    night("green", "00ff00"),
    night("blue", "508cff"),
    night("yellow", "ffe600"),
    night("cyan", "00e6ff"),
    night("pink", "ff60c0"),
    night("orange", "ff9600"),
    mono("Blue", "0000aa ffffff"),
    mono("Green", "006400 ffffff"),
    mono("Gray", "c0c0c0 000000"),
    mono("Black", "000000 ffffff"),
    mono("Pink", "be1478 ffffff"),
    mono("Orange", "be4600 ffffff"),
    mono("Yellow", "826e00 ffffff"),
    mono("Cyan", "006e82 ffffff"),
    // From WSJT-X's Palettes folder (GPL-3.0-or-later), evenly spaced.
    wsjtx("Default", "000000 000688 0013c6 0020ef aca769 c2c631 e1e46b ffff00 ff3300"),
    wsjtx("Digipan", "000000 000040 000080 0000d9 96935c b7ba2e e1e46b ffff00 ff3300"),
    wsjtx("Fldigi", "000000 0000b1 036ee3 00cccc dfdfdf 00ea00 f4f400 fa7e00 f40000"),
    wsjtx("Linrad", "000000 000009 000015 000022 00002d 000039 000043 00004d 000056 00005e 000c65 00176a 00236e 002e71 003973 004473 004e72 005870 00616c 006a67 007261 007a5a 008151 008848 008d3e 009233 009727 0b9a1b 1d9d0f 2e9e02 3f9f00 4f9f00 609f00 6f9d00 7f9b00 8e9800 9c9400 a98f00 b68a00 c18300 cc7c00 d67500 df6d00 e76400 ee5b00 f45100 f84700 fc3c05 fe3213 ff2621 ff2f2f ff3d3d ff4b4b ff5a5a ff6969 ff7979 ff8a8a ff9c9c ffafaf ffc4c4 ffdada fff3f3 ffffff ffffff ffffff"),
    wsjtx("Scope", "000000 0000a7 004fff 00efff 00ff4b 5fff00 ffff00 ff7f00 ff0000"),
    wsjtx("Rainbow", "0000a3 0057bf 00cfdb 00f78b 00ff17 5fff00 dbff00 ffab9b ffffff"),
    wsjtx("Jungle", "000000 6b4300 df8f00 ff7b1b ff5b47 ffc35f c3ff6f 97ff97 ffffff"),
    wsjtx("Banana", "000000 3b3b1b 77773b b3b35b e3e37b ebeb97 efefb7 f7f7db ffffff"),
    wsjtx("Blue1", "000002 000040 070b80 272fc0 5f73d9 97b3e7 bbcbef dbe3f7 ffffff"),
    wsjtx("Gray1", "000000 454545 636363 797979 8c8c8c 9d9d9d acacac bababa c7c7c7"),
    wsjtx("Green1", "000000 002000 004000 006000 008000 00a000 00c000 00e000 ffffff"),
    wsjtx("Orange", "000000 3f1b00 833f00 c75f00 fb7f0b fb9b47 fbbb83 fbdbbf ffffff"),
  ];
})();

/** How well two colors stand out from each other: from 1, not at all, to 21. */
function contrast(a, b) {
  const light = (c) => {
    if (typeof c === "string") c = c[0] === "#" ? wfHex(c.slice(1))[0] : c.match(/\d+/g).map(Number);
    const [r, g, bl] = c.map((v) => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
  };
  const [x, y] = [light(a), light(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

const WF_NOISE = 54;   // the usual level of band noise

/** The ramp with signals brighter (gain up to 10) or dimmer (down to -10). Noise keeps its color. */
function wfGain(ramp, gain) {
  const by = 10 ** (Math.max(-10, Math.min(10, Number(gain) || 0)) / 20);
  return ramp.map((_, i) => ramp[Math.max(0, Math.min(255, Math.round(WF_NOISE + (i - WF_NOISE) * by)))]);
}

/** A theme's colors for the waterfall (256 levels) and for everything drawn on and around it. */
function wfColors(id, gain = 0) {
  const theme = WF_THEMES.find((t) => t.id === id) || WF_THEMES[0], stops = theme.stops;
  const ramp = [];
  for (let i = 0; i < 256; i++) {
    const t = i / 255;
    let j = 0;
    for (let k = 0; k < stops.length; k++) if (stops[k][0] <= t) j = k;
    const a = stops[j], b = stops[Math.min(j + 1, stops.length - 1)];
    const f = b[0] > a[0] ? (t - a[0]) / (b[0] - a[0]) : 0;
    ramp.push(a[1].map((v, n) => Math.round(v + (b[1][n] - v) * f)));
  }
  if (theme.id === "classic")
    return { ramp: wfGain(ramp, gain), ink: "#ffffff", scaleInk: "#ffffff", tx: "#ff3333", rx: "#33e64d", outline: null, scale: "#1f1f1f", spectrum: "rgb(5,15,107)", trace: "#4dff4d" };
  const rgb = (c) => `rgb(${c.join(",")})`, noise = ramp[WF_NOISE];
  const on = (c) => contrast("#ffffff", c) >= contrast("#000000", c) ? "#ffffff" : "#000000", ink = on(noise);
  // Tx stays red and Rx green: lighter or darker as the background needs, else with an outline.
  const pick = (colors) => colors.find((c) => contrast(c, noise) >= 2.5);
  let tx = pick(["#ff3333", "#c40000"]), rx = pick(["#33e64d", "#007a22"]), outline = null;
  if (!tx || !rx) { tx = tx || "#ff3333"; rx = rx || "#33e64d"; outline = ink; }
  const spectrum = ramp[24], trace = [190, 220, 255].map((i) => ramp[i]).find((c) => contrast(c, spectrum) >= 3);
  return { ramp: wfGain(ramp, gain), ink, scaleInk: on(ramp[0]), tx, rx, outline, scale: rgb(ramp[0]), spectrum: rgb(spectrum), trace: trace ? rgb(trace) : ink };
}
