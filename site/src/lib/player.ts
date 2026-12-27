import type { ScreenName } from "../data/pictures";
import type { SceneId } from "../data/scenes";
import { isCalm, query, SPRING } from "./motion";
import { plays } from "./plays";

type Button = "triangle" | "circle" | "cross" | "square";

export interface Stage {
  root: HTMLElement;
  part: <T extends Element = HTMLElement>(name: string) => T;
  wait: (ms: number) => Promise<void>;
  show: (screen: ScreenName) => void;
  say: (index: number) => void;
  press: (button: Button) => Promise<void>;
  photo: (name: string) => Promise<void>;
  tween: (ms: number, draw: (progress: number) => void) => Promise<void>;
  animate: (
    element: Element,
    frames: Keyframe[],
    options: KeyframeAnimationOptions,
  ) => Promise<void>;
}

class ReplayedError extends Error {}

const ease = (p: number) => (p < 0.5 ? 2 * p * p : 1 - (2 - 2 * p) ** 2 / 2);

const makeStage = (
  scene: HTMLElement,
  root: HTMLElement,
  isCurrent: () => boolean,
): Stage => {
  const part: Stage["part"] = (name) => query(root, `[data-el="${name}"]`);

  const check = () => {
    if (!isCurrent()) throw new ReplayedError();
  };

  const wait: Stage["wait"] = async (ms) => {
    if (!isCalm) await new Promise((resolve) => setTimeout(resolve, ms));
    check();
  };

  const show: Stage["show"] = (screen) => {
    root.querySelectorAll<HTMLElement>("[data-pic]").forEach((picture) => {
      const isOn = picture.dataset.pic === screen;
      picture.classList.toggle("on", isOn);
      if (!(picture instanceof HTMLVideoElement)) return;
      picture.muted = true; // a cloned video can lose its muted state, which blocks autoplay
      if (isOn && !isCalm) picture.play().catch(() => {});
      else picture.pause();
    });
  };

  const say: Stage["say"] = (index) => {
    const message = scene.querySelectorAll("[data-message]")[index];
    message.classList.add("in");
    if (isCalm) return;
    message.animate(
      { transform: ["scale(.8)", "none"], opacity: [0, 1] },
      { duration: 220, easing: SPRING },
    );
  };

  const press: Stage["press"] = async (button) => {
    const key = query(root, `[data-b="${button}"]`);
    key.classList.add("down");
    await wait(190);
    key.classList.remove("down");
    await wait(60);
  };

  const tween: Stage["tween"] = (ms, draw) =>
    new Promise((resolve, reject) => {
      if (isCalm) {
        draw(1);
        return resolve();
      }
      const start = performance.now();
      const step = (now: number) => {
        if (!isCurrent()) return reject(new ReplayedError());
        const progress = Math.min(1, Math.max(0, (now - start) / ms));
        draw(ease(progress));
        if (progress < 1) requestAnimationFrame(step);
        else resolve();
      };
      requestAnimationFrame(step);
    });

  const animate: Stage["animate"] = async (element, frames, options) => {
    const timing = isCalm ? { duration: 0, delay: 0 } : {};
    const animation = element.animate(frames, {
      fill: "both",
      ...options,
      ...timing,
    });
    await animation.finished.catch(() => {});
    check();
  };

  //* flashes the screen, then drops a print of it onto the page
  const photo: Stage["photo"] = async (name) => {
    const print = part(name);
    const screen = query<HTMLElement>(root, "[data-screen]");
    const from = screen.getBoundingClientRect();
    const box = root.getBoundingClientRect();
    const x =
      from.left +
      from.width / 2 -
      (box.left + print.offsetLeft + print.offsetWidth / 2);
    const y =
      from.top +
      from.height / 2 -
      (box.top + print.offsetTop + print.offsetHeight / 2);
    const start = `translate(${x}px,${y}px) scale(${from.width / print.offsetWidth}) rotate(0deg)`;
    const turn = getComputedStyle(print).getPropertyValue("--turn");

    if (!isCalm) {
      const fade = (p: number) =>
        screen.style.setProperty("--flash", `${p < 0.1 ? 1 : (1 - p) ** 1.5}`);
      tween(420, fade).catch(() => {});
    }
    await animate(
      print,
      [
        { transform: start, opacity: 0 },
        { transform: start, opacity: 1, offset: 0.2 },
        {
          transform: `translate(0px,0px) scale(1) rotate(${turn})`,
          opacity: 1,
        },
      ],
      { duration: 620, delay: 80, easing: SPRING },
    );
  };

  return { root, part, wait, show, say, press, photo, tween, animate };
};

const startScene = (scene: HTMLElement) => {
  const root = query<HTMLElement>(scene, "[data-stage]");
  const play = plays[scene.id as SceneId];
  const original = [...root.childNodes].map((node) => node.cloneNode(true));
  let run = 0;

  const start = async () => {
    const id = ++run;
    if (id > 1) {
      scene
        .querySelectorAll("[data-message]")
        .forEach((message) => message.classList.remove("in"));
      root.replaceChildren(...original.map((node) => node.cloneNode(true)));
      root
        .querySelectorAll("img")
        .forEach((image) => (image.loading = "eager"));
    }
    try {
      await play(makeStage(scene, root, () => id === run));
    } catch (error) {
      if (!(error instanceof ReplayedError)) throw error;
    }
  };

  root.addEventListener("click", start);

  const nearby = new IntersectionObserver(
    ([entry]) => {
      if (!entry.isIntersecting) return;
      nearby.disconnect();
      root
        .querySelectorAll("video")
        .forEach((video) => (video.preload = "auto"));
    },
    { rootMargin: "100% 0px" },
  );
  nearby.observe(root);

  const inView = new IntersectionObserver(
    ([entry]) => {
      if (!entry.isIntersecting) return;
      inView.disconnect();
      if (run === 0) start();
    },
    { threshold: 0.55 },
  );
  inView.observe(root);
};

export const startScenes = () => {
  document.querySelectorAll<HTMLElement>("[data-scene]").forEach(startScene);
};
