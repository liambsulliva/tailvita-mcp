import type { SceneId } from "../data/scenes";
import { FALL, isCalm, query, SPRING } from "./motion";
import type { Stage } from "./player";

const playNetwork = async ({ part, wait, say, press, show, tween }: Stage) => {
  const wire = part<SVGPathElement>("wire");
  const pulse = part<SVGCircleElement>("pulse");
  const length = wire.getTotalLength();
  const travel = (isBack: boolean) =>
    tween(850, (progress) => {
      const at = wire.getPointAtLength(
        length * (isBack ? 1 - progress : progress),
      );
      pulse.setAttribute("cx", `${at.x}`);
      pulse.setAttribute("cy", `${at.y}`);
      pulse.style.opacity = progress < 1 ? "1" : "0";
    });

  await wait(500);
  say(0);
  await wait(700);
  await travel(false);
  await press("cross");
  show("loading");
  await travel(true);
  part<SVGRectElement>("answer").style.opacity = "1";
  say(1);
  await wait(1100);
  show("play");
};

const playBuilds = async ({
  root,
  part,
  wait,
  say,
  press,
  show,
  animate,
}: Stage) => {
  const box = part("package");
  const app = part("app");
  const icon = query(app, "img");

  await wait(500);
  say(0);
  await wait(700);
  const stage = root.getBoundingClientRect();
  const target = icon.getBoundingClientRect();
  const x = target.left - stage.left + (target.width - box.offsetWidth) / 2;
  const y = target.top - stage.top;
  await animate(
    box,
    [
      {
        opacity: 1,
        transform: `translate(${x}px,${-stage.top - 120}px) rotate(-25deg)`,
      },
      { opacity: 1, transform: `translate(${x}px,${y}px) rotate(0deg)` },
    ],
    { duration: 520, easing: FALL },
  );
  box.getAnimations().forEach((animation) => animation.cancel());
  app.style.visibility = "visible";
  app.animate(
    { transform: ["scale(1.2,.72)", "scale(.95,1.08)", "none"] },
    { duration: isCalm ? 0 : 260, easing: "ease-out" },
  );
  say(1);
  await wait(900);
  await press("cross");

  show("vitdirstat");
  const picture = query<HTMLElement>(root, '[data-pic="vitdirstat"]');
  const screen = query(root, "[data-screen]").getBoundingClientRect();
  const from = icon.getBoundingClientRect();
  const originX = (from.left + from.width / 2 - screen.left) / screen.width;
  const originY = (from.top + from.height / 2 - screen.top) / screen.height;
  picture.style.zIndex = "1";
  picture.style.transformOrigin = `${originX * 100}% ${originY * 100}%`;
  await animate(
    picture,
    [
      { transform: "scale(.12)", borderRadius: "50%" },
      { transform: "none", borderRadius: "0" },
    ],
    { duration: 340, easing: "cubic-bezier(.3,.9,.4,1)" },
  );
  await wait(500);
  await press("triangle");
  await wait(250);
  say(2);
};

const playFix = async ({ wait, say, show, photo }: Stage) => {
  await wait(600);
  say(0);
  await wait(900);
  await photo("before");
  await wait(350);
  say(1);
  await wait(1100);
  show("loading");
  await wait(1100);
  show("card-fixed");
  await wait(550);
  await photo("after");
  await wait(300);
  say(2);
};

const playVideo = async ({ part, wait, say, show, animate, tween }: Stage) => {
  const film = part("film");
  const head = part("head");
  const found = part("found");
  const time = part("time");
  const moveHead = (x: number) => (head.style.transform = `translateX(${x}px)`);

  show("play");
  await wait(900);
  show("white");
  await wait(50);
  show("play");
  await wait(500);
  film.querySelectorAll("img").forEach((frame, i) => {
    const frames = [
      { opacity: 0, transform: "translateY(-90%) scale(1.5)" },
      { opacity: 1, transform: "none" },
    ];
    animate(frame, frames, {
      duration: 300,
      delay: i * 70,
      easing: SPRING,
    }).catch(() => {});
  });
  await wait(900);
  say(0);
  await wait(1250);

  const middle = found.offsetLeft + found.offsetWidth / 2;
  const width = film.offsetWidth - 16;
  head.style.opacity = "1";
  await tween(1300, (progress) => moveHead(progress * width));
  await tween(420, (progress) =>
    moveHead(width + (middle - 8 - width) * progress),
  );
  show("white");
  head.style.opacity = "0";

  time.style.left = `${middle + found.offsetWidth * 0.62}px`;
  time.style.bottom = `${found.offsetHeight + 16}px`;
  animate(found, [{ transform: "none" }, { transform: "scale(1.9)" }], {
    duration: 260,
    easing: SPRING,
  }).catch(() => {});
  animate(
    time,
    [
      { opacity: 0, transform: "scale(.6)" },
      { opacity: 1, transform: "none" },
    ],
    { duration: 260, delay: 120, easing: SPRING },
  ).catch(() => {});
  await wait(250);
  say(1);
};

const playGame = async ({ root, part, wait, say, show, photo }: Stage) => {
  const print = part<HTMLCanvasElement>("now");
  show("play");
  await wait(900);
  say(0);
  await wait(900);
  const video = query<HTMLVideoElement>(root, "video");
  if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA) {
    await new Promise((resolve) =>
      video.addEventListener("loadeddata", resolve, { once: true }),
    );
    await wait(0);
  }
  print.getContext("2d")?.drawImage(video, 0, 0, print.width, print.height);
  await photo("now");
  await wait(400);
  say(1);
};

const playSetup = async ({ part, wait, press, show, animate }: Stage) => {
  await wait(800);
  await press("cross");
  show("app-qr");
  await wait(1900);
  show("app-share");
  await wait(1300);
  await press("cross");
  show("app-on");
  await wait(1100);
  await press("cross");
  show("app-connect");
  await wait(900);
  await animate(
    part("phone"),
    [
      { opacity: 1, transform: "translateY(130%) rotate(8deg)" },
      { opacity: 1, transform: "none" },
    ],
    { duration: 460, easing: SPRING },
  );
};

export const plays: Record<SceneId, (stage: Stage) => Promise<void>> = {
  network: playNetwork,
  builds: playBuilds,
  fix: playFix,
  video: playVideo,
  game: playGame,
  setup: playSetup,
};
