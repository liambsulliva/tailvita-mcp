<script lang="ts">
	import { app, type Overlay } from '../lib/app.svelte';
	import { fit } from '../lib/fit';
	import { qrPanelSide } from '../lib/qr';
	import Panel from './Panel.svelte';
	import QrCode from './QrCode.svelte';

	interface DialogProps {
		overlay: Overlay;
	}

	let { overlay }: DialogProps = $props();

	const isCode = $derived(overlay.kind === 'signin' || overlay.kind === 'code');
	const url = $derived(overlay.kind === 'signin' ? app.signInUrl : app.setupUrl);
	const title = $derived(overlay.kind === 'signin' ? 'Sign in to Tailscale' : overlay.title);
	const verb = $derived(overlay.kind === 'code' || overlay.kind === 'ask' ? overlay.verb : null);
	const dismiss = $derived(
		overlay.kind === 'notice'
			? 'Back'
			: overlay.kind === 'code' && verb === 'Done'
				? null
				: 'Cancel'
	);
</script>

<Panel label={title} width={isCode ? qrPanelSide(url) : 520} isSquare={isCode}>
	{#if isCode}
		<div class="flex flex-1 flex-col items-center justify-center gap-4 px-6 py-4 text-center">
			<h2 class="text-heading font-bold tracking-[-0.02em]">{title}</h2>
			<QrCode text={url} />
			<p class="max-w-full truncate text-meta" use:fit>{url.replace(/^https?:\/\//, '')}</p>
		</div>
	{:else}
		<div class="flex flex-col gap-2 px-6 py-4">
			<h2 class="text-heading font-bold tracking-[-0.02em]">{title}</h2>
			{#if 'note' in overlay && overlay.note}<p class="text-meta">{overlay.note}</p>{/if}
		</div>
	{/if}
	<p class="flex gap-4 border-t border-line px-6 py-3 text-meta text-muted">
		{#if verb}
			<button class="hover:text-fg" onclick={() => app.confirm()}>
				<span class="font-bold text-fg">×</span>
				{verb}
			</button>
		{/if}
		{#if dismiss}
			<button class="hover:text-fg" onclick={() => app.dismiss()}>
				<span class="font-bold text-fg">○</span>
				{dismiss}
			</button>
		{/if}
	</p>
</Panel>
