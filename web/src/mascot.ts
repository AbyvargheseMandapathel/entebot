// KochuKunj mascots: small SVG characters (a coloured shape with a face). Drawn from scratch.
// Every value that reaches the DOM comes from the fixed lists below, never from saved text.

export const SHAPES = ["bunny", "star", "robot", "octopus", "circle", "squircle", "cloud", "ghost", "arrow", "capsule", "hexagon", "diamond"] as const;
export const COLORS = {
  green: ["#4ade80", "#059669"],
  blue: ["#7dd3fc", "#2563eb"],
  red: ["#fda4af", "#dc2626"],
  orange: ["#fdba74", "#ea580c"],
  purple: ["#d8b4fe", "#7c3aed"],
  teal: ["#5eead4", "#0d9488"],
  pink: ["#f9a8d4", "#db2777"],
  amber: ["#fde68a", "#d97706"],
} as const satisfies Record<string, readonly [string, string]>;
export const EXPRESSIONS = ["happy", "grin", "wink", "sleepy", "surprised", "smug", "focus", "love", "sad", "curious"] as const;

/** The characters, in the order they sit on /avatars.png: 7 per row, one block of rows per layer (made by web/art/build-avatars.py). */
export const PEOPLE = [
  "KochuKunj", "Moosakka", "Chettan", "Chechi", "Ammachi", "Appooppan", "Monu",
  "Molu", "Maveli", "Kochunni", "Unniyarcha", "Aashaan", "Pappan", "Dasan",
  "Vijayan", "Ramanan", "Georgekutty", "Sethu", "Balan", "Clara", "Ganga",
] as const;
const SHEET = { url: "/avatars.png", cols: 7, cell: 208, layers: 5 };
/** What each character does with their hands; everyone else greets with a namaste. */
const ACTS: Partial<Record<Person, "sip" | "fan" | "type" | "row" | "drum" | "toss">> = {
  Moosakka: "sip", Chettan: "sip", Kochunni: "sip", Dasan: "sip", Sethu: "sip", Clara: "sip", Appooppan: "sip", Georgekutty: "sip", Balan: "sip",
  Ammachi: "fan", Unniyarcha: "fan", Ganga: "fan", Monu: "type", Pappan: "row", Ramanan: "drum", Vijayan: "toss",
};

export type Person = (typeof PEOPLE)[number];
export type Shape = (typeof SHAPES)[number];
export type ColorId = keyof typeof COLORS;
export type Expression = (typeof EXPRESSIONS)[number];
export interface Avatar { shape: Shape; color: ColorId; expression: Expression; /** Drawn instead of the mascot when set. */ person?: Person }

const NS = "http://www.w3.org/2000/svg";
const INK = "#16201c";

const hash = (s: string) => [...s].reduce((h, c) => (Math.imul(h, 31) + c.charCodeAt(0)) >>> 0, 7);
const pick = <T,>(list: readonly T[], n: number): T => list[n % list.length] as T;

/** A stable mascot for a name, so every agent looks like itself before anyone picks. */
export function seedAvatar(name: string): Avatar {
  const h = hash(name.toLowerCase());
  return {
    shape: pick(SHAPES, h),
    color: pick(Object.keys(COLORS) as ColorId[], h >>> 3),
    expression: pick(EXPRESSIONS, h >>> 7),
  };
}

export function randomAvatar(): Avatar {
  const r = (n: number) => Math.floor(Math.random() * n);
  return { shape: pick(SHAPES, r(99)), color: pick(Object.keys(COLORS) as ColorId[], r(99)), expression: pick(EXPRESSIONS, r(99)) };
}

/** Parse a saved avatar; anything that is not on the allow-lists falls back to the name's seed. */
export function parseAvatar(saved: string, name: string): Avatar {
  const seed = seedAvatar(name);
  try {
    const o = JSON.parse(saved) as Record<string, unknown>;
    return {
      shape: (SHAPES as readonly unknown[]).includes(o.shape) ? (o.shape as Shape) : seed.shape,
      color: typeof o.color === "string" && o.color in COLORS ? (o.color as ColorId) : seed.color,
      expression: (EXPRESSIONS as readonly unknown[]).includes(o.expression) ? (o.expression as Expression) : seed.expression,
      ...((PEOPLE as readonly unknown[]).includes(o.person) ? { person: o.person as Person } : {}),
    };
  } catch {
    return seed;
  }
}

function el<K extends keyof SVGElementTagNameMap>(tag: K, attrs: Record<string, string | number>, ...kids: SVGElement[]): SVGElementTagNameMap[K] {
  const e = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  e.append(...kids);
  return e;
}

// Body of each shape in a 100x100 box, and where its face sits.
function starPoints(cx: number, cy: number, ro: number, ri: number): string {
  return Array.from({ length: 10 }, (_, i) => {
    const r = i % 2 ? ri : ro, a = (Math.PI / 5) * i - Math.PI / 2;
    return `${(cx + r * Math.cos(a)).toFixed(1)},${(cy + r * Math.sin(a)).toFixed(1)}`;
  }).join(" ");
}

function body(shape: Shape, fill: string): { parts: SVGElement[]; face: [number, number] } {
  // Round the corners of straight-edged shapes by stroking them with their own colour.
  const soft = (points: string, w: number) =>
    el("polygon", { points, fill, stroke: fill, "stroke-width": w, "stroke-linejoin": "round" });
  switch (shape) {
    case "bunny":
      return {
        parts: [
          el("rect", { x: 27, y: 3, width: 16, height: 44, rx: 8, fill, transform: "rotate(-8 35 25)" }),
          el("rect", { x: 57, y: 3, width: 16, height: 44, rx: 8, fill, transform: "rotate(8 65 25)" }),
          el("ellipse", { cx: 50, cy: 62, rx: 38, ry: 30, fill }),
        ],
        face: [50, 62],
      };
    case "star": return { parts: [soft(starPoints(50, 53, 36, 21), 15)], face: [50, 54] };
    case "robot":
      return {
        parts: [
          el("rect", { x: 47, y: 5, width: 6, height: 14, rx: 3, fill }), el("circle", { cx: 50, cy: 8, r: 6, fill }),
          el("circle", { cx: 9, cy: 54, r: 8, fill }), el("circle", { cx: 91, cy: 54, r: 8, fill }),
          el("rect", { x: 14, y: 20, width: 72, height: 64, rx: 22, fill }),
        ],
        face: [50, 52],
      };
    case "octopus":
      return {
        parts: [
          el("circle", { cx: 26, cy: 80, r: 10, fill }), el("circle", { cx: 42, cy: 85, r: 10, fill }),
          el("circle", { cx: 58, cy: 85, r: 10, fill }), el("circle", { cx: 74, cy: 80, r: 10, fill }),
          el("rect", { x: 18, y: 50, width: 64, height: 32, rx: 10, fill }),
          el("circle", { cx: 50, cy: 42, r: 33, fill }),
        ],
        face: [50, 46],
      };
    case "arrow": return { parts: [soft("24,18 84,50 24,82", 18)], face: [44, 50] };
    case "circle": return { parts: [el("circle", { cx: 50, cy: 50, r: 41, fill })], face: [50, 52] };
    case "squircle": return { parts: [el("rect", { x: 10, y: 10, width: 80, height: 80, rx: 30, fill })], face: [50, 52] };
    case "capsule": return { parts: [el("rect", { x: 22, y: 8, width: 56, height: 84, rx: 28, fill })], face: [50, 46] };
    case "hexagon": return { parts: [soft("50,12 84,31 84,69 50,88 16,69 16,31", 12)], face: [50, 51] };
    case "diamond": return { parts: [soft("50,14 86,50 50,86 14,50", 14)], face: [50, 52] };
    case "cloud":
      return {
        parts: [
          el("circle", { cx: 32, cy: 60, r: 20, fill }), el("circle", { cx: 68, cy: 60, r: 20, fill }),
          el("circle", { cx: 50, cy: 42, r: 24, fill }), el("rect", { x: 32, y: 52, width: 36, height: 30, rx: 12, fill }),
        ],
        face: [50, 58],
      };
    case "ghost":
      return {
        parts: [el("path", { d: "M20 88 V46 a30 30 0 0 1 60 0 V88 l-10 -9 l-10 9 l-10 -9 l-10 9 l-10 -9z", fill, stroke: fill, "stroke-width": 6, "stroke-linejoin": "round" })],
        face: [50, 52],
      };
  }
}

function face(expr: Expression, [ax, ay]: [number, number]): SVGElement {
  const lx = ax - 11, rx = ax + 11, ey = ay - 4, my = ay + 11;
  const stroke = { fill: "none", stroke: INK, "stroke-width": 3, "stroke-linecap": "round", "stroke-linejoin": "round" };
  const eye = (x: number, r = 6.5, px = 0, py = 1) =>
    el("g", {}, el("ellipse", { cx: x, cy: ey, rx: r, ry: r * 1.15, fill: "#fff" }), el("circle", { cx: x + px, cy: ey + py, r: r * 0.5, fill: INK, class: "pupil" }));
  const arc = (x: number, up: boolean) => el("path", { d: `M${x - 6} ${ey} q6 ${up ? -6 : 6} 12 0`, ...stroke });
  const heart = (x: number) =>
    el("path", { d: `M${x} ${ey + 6} C${x - 13} ${ey - 3} ${x - 4} ${ey - 12} ${x} ${ey - 4} C${x + 4} ${ey - 12} ${x + 13} ${ey - 3} ${x} ${ey + 6}Z`, fill: "#e11d48", class: "heart" });
  const smile = el("path", { d: `M${ax - 8} ${my} q8 8 16 0`, ...stroke });
  const eyes = el("g", { class: "eyes" });
  const mouth = el("g", {});
  switch (expr) {
    case "happy": eyes.append(eye(lx), eye(rx)); mouth.append(smile); break;
    case "grin":
      eyes.append(eye(lx), eye(rx));
      mouth.append(el("path", { d: `M${ax - 9} ${my - 1} h18 a9 9 0 0 1 -18 0z`, fill: INK, stroke: INK, "stroke-width": 2, "stroke-linejoin": "round" }));
      break;
    case "wink": eyes.append(eye(lx), arc(rx, true)); mouth.append(smile); break;
    case "sleepy": eyes.append(arc(lx, false), arc(rx, false)); mouth.append(el("path", { d: `M${ax - 4} ${my + 1} h8`, ...stroke })); break;
    case "surprised":
      eyes.append(eye(lx, 7.5, 0, 0), eye(rx, 7.5, 0, 0));
      mouth.append(el("circle", { cx: ax, cy: my + 2, r: 4, ...stroke }));
      break;
    case "smug":
      eyes.append(eye(lx, 6.5, 1.5, 2), eye(rx, 6.5, 1.5, 2));
      eyes.append(el("path", { d: `M${lx - 8} ${ey - 3} h16 M${rx - 8} ${ey - 3} h16`, ...stroke, "stroke-width": 3.5 }));
      mouth.append(el("path", { d: `M${ax - 7} ${my + 2} q7 4 15 -3`, ...stroke }));
      break;
    case "focus":
      eyes.append(el("path", { d: `M${lx - 6} ${ey} h12 M${rx - 6} ${ey} h12`, ...stroke, "stroke-width": 3.5 }));
      mouth.append(el("path", { d: `M${ax - 5} ${my + 1} h10`, ...stroke }));
      break;
    case "love": eyes.append(heart(lx), heart(rx)); mouth.append(smile); break;
    case "sad":
      eyes.append(eye(lx, 6.5, 0, 2.5), eye(rx, 6.5, 0, 2.5));
      mouth.append(el("path", { d: `M${ax - 7} ${my + 5} q7 -7 14 0`, ...stroke }));
      break;
    case "curious":
      eyes.append(eye(lx, 6.5, 2, -1.5), eye(rx, 6.5, 2, -1.5));
      mouth.append(el("path", { d: `M${ax - 4} ${my + 1} h8`, ...stroke }));
      break;
  }
  return el("g", { class: "faceg" }, eyes, mouth);
}

let uid = 0;

// Pupils follow the pointer: one listener nudges every mascot on screen toward it.
const alive = new Set<SVGSVGElement>();
let pending: PointerEvent | null = null;
addEventListener("pointermove", (e) => {
  if (pending) { pending = e; return; }
  pending = e;
  requestAnimationFrame(() => {
    const ev = pending!; pending = null;
    for (const m of alive) {
      if (!m.isConnected) { alive.delete(m); continue; }
      const r = m.getBoundingClientRect();
      const dx = ev.clientX - (r.left + r.width / 2), dy = ev.clientY - (r.top + r.height / 2);
      const d = Math.hypot(dx, dy) || 1, k = Math.min(1, d / 160);
      m.style.setProperty("--mx", String((dx / d) * k));
      m.style.setProperty("--my", String((dy / d) * k));
    }
  });
}, { passive: true });

/** One character: layers from the sheet that move on their own, with live eyes that blink and look around. */
function person(p: Person, size: number, working: boolean): SVGSVGElement {
  const { url, cols, cell, layers } = SHEET, i = PEOPLE.indexOf(p), rows = Math.ceil(PEOPLE.length / cols);
  const id = `mp${uid++}`;
  const layer = (n: number) =>
    el("svg", { x: 4, y: 4, width: 92, height: 92, viewBox: `${(i % cols) * cell} ${(Math.floor(i / cols) + n * rows) * cell} ${cell} ${cell}`, overflow: "hidden" },
      el("image", { href: url, width: cols * cell, height: layers * rows * cell }));
  // Every face shares one layout; the Kathakali make-up sits a touch lower.
  const [ey, r] = p === "Aashaan" ? [47.9, 2.45] : [46.6, 2.3];
  const eye = (x: number) => el("circle", { cx: x, cy: ey, r, fill: INK, class: "pupil" });
  const head = el("g", { class: "headg" }, layer(4), el("g", { class: "eyes" }, eye(42), eye(58)));
  const svg = el("svg", { viewBox: "0 0 100 100", width: size, height: size, role: "img", "aria-hidden": "true" },
    el("defs", {}, el("clipPath", { id }, el("circle", { cx: 50, cy: 50, r: 46 }))),
    el("g", { "clip-path": `url(#${id})` },
      layer(0), el("g", { class: "headg" }, layer(1)), el("g", { class: "torso" }, layer(2)),
      el("g", { class: `hands ${ACTS[p] ?? "namaste"}` }, layer(3)), head));
  svg.setAttribute("class", `mascot person${working ? " work" : ""}`);
  svg.style.setProperty("--d", `${(-Math.random() * 6).toFixed(2)}s`);
  alive.add(svg);
  return svg;
}

/** Draw an agent's face: its character if it has one, otherwise a puffy 3D-style mascot. `working` makes it look focused and bob while its agent is busy. */
export function mascot(a: Avatar, size: number, opts: { working?: boolean } = {}): SVGSVGElement {
  if (a.person) return person(a.person, size, !!opts.working);
  const id = `mg${uid++}`;
  const [c1, c2] = COLORS[a.color];
  const stop = (o: number, c: string, op = 1) => el("stop", { offset: o, "stop-color": c, "stop-opacity": op });
  const ugrad = { gradientUnits: "userSpaceOnUse", cx: 38, cy: 32, r: 78, fx: 34, fy: 26 };
  const base = el("radialGradient", { id, ...ugrad }, stop(0, c1), stop(0.55, c1), stop(1, c2));
  // Edge darkening gives the soft, inflated look.
  const shade = el("radialGradient", { id: id + "s", ...ugrad }, stop(0.5, "#000", 0), stop(1, "#000", 0.3));
  const blur = el("filter", { id: id + "b", x: "-30%", y: "-30%", width: "160%", height: "160%" }, el("feGaussianBlur", { stdDeviation: 2.2 }));
  const wide = el("filter", { id: id + "w", x: "-30%", y: "-100%", width: "160%", height: "300%" }, el("feGaussianBlur", { stdDeviation: 2.5 }));
  const { parts, face: anchor } = body(a.shape, `url(#${id})`);
  const { parts: shadeParts } = body(a.shape, `url(#${id}s)`);
  const ground = el("ellipse", { cx: 50, cy: 95, rx: 28, ry: 3.2, fill: "#000", opacity: 0.28, filter: `url(#${id}w)`, class: "ground" });
  const gloss = el("ellipse", { cx: 34, cy: 30, rx: 12, ry: 6, fill: "#fff", opacity: 0.55, transform: "rotate(-30 34 30)", filter: `url(#${id}b)` });
  const dot = el("circle", { cx: 26, cy: 40, r: 2, fill: "#fff", opacity: 0.7 });
  const svg = el("svg", { viewBox: "0 0 100 100", width: size, height: size, role: "img", "aria-hidden": "true" },
    el("defs", {}, base, shade, blur, wide), ground, el("g", { class: "bodyg" }, ...parts, ...shadeParts, gloss, dot, face(opts.working ? "focus" : a.expression, anchor)));
  svg.setAttribute("class", `mascot${opts.working ? " work" : ""}`);
  svg.dataset.expr = a.expression;
  svg.style.setProperty("--d", `${(-Math.random() * 6).toFixed(2)}s`); // each one breathes out of step with the others
  alive.add(svg);
  return svg;
}
