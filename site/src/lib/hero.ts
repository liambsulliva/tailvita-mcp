import { FALL, isCalm, query, rand } from "./motion";
import { knock } from "./rain";

interface Piece {
  element: HTMLElement;
  box: DOMRect;
}

let run = 0;

const land = (pieces: Piece[], index: number, isVita: boolean) => {
  const { element, box } = pieces[index];
  const id = run;
  knock(
    box.left + box.width / 2,
    box.bottom + scrollY,
    isVita ? 620 : 300,
    isVita ? 15 : 8,
  );
  if (isVita)
    setTimeout(() => id === run && element.classList.remove("off"), 260);

  const squash = isVita
    ? ["scale(1.03,.9)", "scale(.99,1.03)"]
    : ["scale(1.1,.76)", "scale(.97,1.07)"];
  element.animate(
    { transform: [...squash, "none"] },
    { duration: 230, easing: "ease-out" },
  );

  pieces.slice(0, index).forEach((piece, i) => {
    const distance = isVita ? 1.4 : index - i;
    if (distance > 4) return;
    const lift = (-0.06 * Math.min(box.height, 260)) / distance;
    const hop = `translateY(${lift}px) rotate(${rand(-2, 2) / distance}deg)`;
    piece.element.animate(
      { transform: ["none", hop, "none"] },
      { duration: 170, easing: "ease-out", composite: "add" },
    );
  });
};

const playHero = (title: HTMLElement, vita: HTMLElement) => {
  const id = ++run;
  const elements = [...title.querySelectorAll<HTMLElement>(".ch"), vita];
  elements.forEach((element) =>
    element.getAnimations().forEach((animation) => animation.cancel()),
  );
  vita.classList.add("off");

  const pieces = elements.map((element) => ({
    element,
    box: element.getBoundingClientRect(),
  }));
  pieces.forEach(({ element, box }, i) => {
    const isVita = element === vita;
    const fall = element.animate(
      { transform: [`translateY(${-(box.bottom + scrollY + 60)}px)`, "none"] },
      {
        duration: isVita ? 380 : 300,
        delay: 150 + i * 95 + (isVita ? 180 : 0),
        easing: FALL,
        fill: "backwards",
      },
    );
    fall.onfinish = () => id === run && land(pieces, i, isVita);
  });
};

export const startHero = () => {
  const title = query<HTMLElement>(document, "[data-title]");
  const vita = query<HTMLElement>(title, "[data-vita]");
  if (!isCalm) {
    playHero(title, vita);
    vita.addEventListener("click", () => playHero(title, vita));
  }
  title.classList.add("ready");
};
