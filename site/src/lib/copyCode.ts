import { query } from "./motion";

export const startCopyButtons = () => {
  document.querySelectorAll<HTMLElement>("[data-code]").forEach((block) => {
    query(block, "[data-copy]").addEventListener("click", async () => {
      await navigator.clipboard.writeText(
        query(block, "pre").textContent ?? "",
      );
      block.dataset.copied = "";
      setTimeout(() => delete block.dataset.copied, 1000);
    });
  });
};
