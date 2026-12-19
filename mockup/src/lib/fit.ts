/** The smallest size metadata shrinks to, as `FIT_MIN` in the app. */
const FIT_MIN = 11;

/** Draws a one-line text smaller when it doesn't fit its box, before `truncate` cuts it. */
export function fit(node: HTMLElement) {
	const shrink = () => {
		node.style.fontSize = '';
		let size = parseFloat(getComputedStyle(node).fontSize);
		while (node.scrollWidth > node.clientWidth && size > FIT_MIN) {
			size -= 1;
			node.style.fontSize = `${size}px`;
		}
	};
	const changes = new MutationObserver(shrink);
	changes.observe(node, { childList: true, characterData: true, subtree: true });
	shrink();
	return { destroy: () => changes.disconnect() };
}
