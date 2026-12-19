<script lang="ts">
	import { makeQr } from '../lib/qr';

	interface QrCodeProps {
		text: string;
	}

	let { text }: QrCodeProps = $props();
	const qr = $derived(makeQr(text));
</script>

<svg
	class="shrink-0"
	width={qr.pixels}
	height={qr.pixels}
	viewBox="0 0 {qr.modules} {qr.modules}"
	shape-rendering="crispEdges"
	role="img"
	aria-label="QR code for {text}"
>
	<rect width={qr.modules} height={qr.modules} fill="#fff" />
	<path d={qr.path} fill="#000" />
</svg>
