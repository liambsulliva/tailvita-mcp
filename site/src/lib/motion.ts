export const isCalm = matchMedia("(prefers-reduced-motion: reduce)").matches;

export const SPRING = "cubic-bezier(.3,1.3,.5,1)";

export const FALL = "cubic-bezier(.5,0,.95,.6)";

export const rand = (min: number, max: number): number =>
  min + Math.random() * (max - min);

export const query = <T extends Element>(
  root: ParentNode,
  selector: string,
): T => {
  const found = root.querySelector<T>(selector);
  if (!found) throw new Error(`Nothing matches ${selector}`);
  return found;
};
