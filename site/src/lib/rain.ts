import Matter from "matter-js";
import { isCalm, query, rand } from "./motion";

const { Engine, Bodies, Body, Composite } = Matter;

const COLORS = {
  triangle: "#1f6b56",
  circle: "#8a2f37",
  cross: "#36539a",
  square: "#84476c",
};
type Kind = keyof typeof COLORS;
const KINDS = Object.keys(COLORS) as Kind[];
const STEP = 1000 / 60;

interface Shape {
  body: Matter.Body;
  kind: Kind;
  radius: number;
  scale: number;
  isLeaving: boolean;
}

const world = Engine.create({ gravity: { x: 0, y: 0.36 } });
let canvas: HTMLCanvasElement;
let ctx: CanvasRenderingContext2D;
let foot: HTMLElement;
let shapes: Shape[] = [];
let edges: Matter.Body[] = [];
let canvasHeight = 0;
let pageWidth = 0;
let pageHeight = 0;
let floorY = 0;
let nextDrop = 0;

const baseSize = () => Math.min(23, 13 + pageWidth / 130);

const pileSize = () =>
  Math.min(120, Math.round((pageWidth * 130) / (2.05 * baseSize()) ** 2));

const makeBody = (
  kind: Kind,
  x: number,
  y: number,
  radius: number,
): Matter.Body => {
  const options = {
    frictionAir: 0.026 * (21 / radius) * rand(0.85, 1.25),
    restitution: 0.3,
    friction: 0.12,
    density: 0.001,
  };
  if (kind === "circle") return Bodies.circle(x, y, radius, options);
  if (kind === "square")
    return Bodies.rectangle(x, y, radius * 1.8, radius * 1.8, options);
  if (kind === "triangle")
    return Bodies.polygon(x, y, 3, radius * 1.25, options);
  const width = radius * 0.42;
  const length = radius * 2.3;
  const parts = [
    Bodies.rectangle(x, y, length, width),
    Bodies.rectangle(x, y, width, length),
  ];
  return Body.create({ ...options, parts });
};

const addShape = (y: number) => {
  const kind = KINDS[Math.floor(Math.random() * KINDS.length)];
  const radius = rand(0.75, 1.3) * baseSize();
  const body = makeBody(kind, rand(40, pageWidth - 40), y, radius);
  Body.setAngle(body, rand(0, Math.PI * 2));
  Body.setAngularVelocity(body, rand(-0.03, 0.03));
  shapes.push({ body, kind, radius, scale: 1, isLeaving: false });
  Composite.add(world.world, body);
};

const layout = () => {
  const root = document.documentElement;
  const density = Math.min(2, devicePixelRatio || 1);
  pageWidth = root.clientWidth;
  pageHeight = root.scrollHeight;
  canvasHeight = Math.min(innerHeight * 2, pageHeight);
  canvas.width = pageWidth * density;
  canvas.height = canvasHeight * density;
  canvas.style.height = `${canvasHeight}px`;
  ctx.setTransform(density, 0, 0, density, 0, 0);
  floorY = pageHeight - foot.offsetHeight + 16; // the pile sits 16px behind the footer

  Composite.remove(world.world, edges);
  const options = { isStatic: true, friction: 0.6 };
  edges = [
    Bodies.rectangle(
      pageWidth / 2,
      floorY + 100,
      pageWidth + 800,
      200,
      options,
    ),
    Bodies.rectangle(-100, pageHeight / 2, 200, pageHeight * 3, options),
    Bodies.rectangle(
      pageWidth + 100,
      pageHeight / 2,
      200,
      pageHeight * 3,
      options,
    ),
  ];
  Composite.add(world.world, edges);
};

const trace = (kind: Kind, radius: number, width: number) => {
  const inset = width / 2;
  ctx.beginPath();
  if (kind === "circle") {
    ctx.arc(0, 0, radius - inset, 0, Math.PI * 2);
  } else if (kind === "square") {
    const start = -radius * 0.9 + inset;
    ctx.rect(start, start, radius * 1.8 - width, radius * 1.8 - width);
  } else if (kind === "cross") {
    const arm = radius * 1.15 - inset;
    ctx.moveTo(-arm, 0);
    ctx.lineTo(arm, 0);
    ctx.moveTo(0, -arm);
    ctx.lineTo(0, arm);
  } else {
    const reach = radius * 1.25 - width;
    [1, 3, 5].forEach((corner) => {
      const angle = (corner * Math.PI) / 3;
      ctx.lineTo(Math.cos(angle) * reach, Math.sin(angle) * reach);
    });
    ctx.closePath();
  }
};

const paint = () => {
  const centered = scrollY - (canvasHeight - innerHeight) / 2;
  const top = Math.round(
    Math.max(0, Math.min(centered, pageHeight - canvasHeight)),
  );
  canvas.style.transform = `translate3d(0,${top}px,0)`;
  ctx.clearRect(0, 0, pageWidth, canvasHeight);
  ctx.lineJoin = "round";
  ctx.lineCap = "round";
  shapes.forEach(({ body, kind, radius, scale }) => {
    const y = body.position.y - top;
    if (y < -90 || y > canvasHeight + 90) return;
    ctx.save();
    ctx.translate(body.position.x, y);
    ctx.rotate(body.angle);
    ctx.scale(scale, scale);
    ctx.lineWidth = radius * 0.36;
    ctx.strokeStyle = COLORS[kind];
    trace(kind, radius, ctx.lineWidth);
    ctx.stroke();
    ctx.restore();
  });
};

const tick = () => {
  Engine.update(world, STEP);
  nextDrop -= STEP;
  if (nextDrop < 0) {
    nextDrop =
      rand(0.6, 1.4) * Math.max(330, 620000 / Math.max(pageWidth, 600));
    addShape(-60);
  }

  const resting = shapes.filter(
    ({ body, isLeaving }) =>
      !isLeaving && body.position.y > floorY - 320 && body.speed < 0.6,
  );
  if (resting.length > pileSize()) resting[0].isLeaving = true;

  shapes = shapes.filter((shape) => {
    if (shape.isLeaving) shape.scale -= 0.05;
    const isGone = shape.scale <= 0 || shape.body.position.y > pageHeight + 200;
    if (isGone) Composite.remove(world.world, shape.body);
    return !isGone;
  });
};

//* pushes the shapes near a landing away from it
export const knock = (x: number, y: number, reach: number, force: number) => {
  shapes.forEach(({ body }) => {
    const dx = body.position.x - x;
    const dy = body.position.y - y;
    const distance = Math.hypot(dx, dy) || 1;
    if (distance > reach) return;
    const push = force * (1 - distance / reach);
    Body.setVelocity(body, {
      x: body.velocity.x + (dx / distance) * push,
      y: body.velocity.y + (dy / distance) * push - push * 0.35,
    });
    Body.setAngularVelocity(
      body,
      body.angularVelocity + rand(-0.012, 0.012) * push,
    );
  });
};

const loop = () => {
  let last = performance.now();
  let owed = 0;
  const frame = (now: number) => {
    owed = Math.min(owed + now - last, STEP * 4);
    last = now;
    while (owed >= STEP) {
      tick();
      owed -= STEP;
    }
    paint();
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
};

export const startRain = () => {
  canvas = query(document, "[data-rain]");
  foot = query(document, "[data-foot]");
  const context = canvas.getContext("2d");
  if (!context) return;
  ctx = context;
  layout();

  const refresh = () => {
    layout();
    paint();
  };
  addEventListener("resize", refresh);
  new ResizeObserver(() => {
    if (document.documentElement.scrollHeight !== pageHeight) refresh();
  }).observe(document.body);

  Array.from({ length: Math.ceil(pageHeight / 130) }, () =>
    addShape(rand(-60, floorY - 500)),
  );
  Array.from({ length: Math.ceil(pileSize() * 0.9) }, () =>
    addShape(rand(floorY - 420, floorY - 40)),
  );

  if (!isCalm) return loop();
  Array.from({ length: 400 }, () => Engine.update(world, STEP)); // enough steps for the pile to settle
  paint();
  addEventListener("scroll", paint, { passive: true });
};
