<script lang="ts">
	interface CopyBlockProps {
		text: string;
		label: string;
	}

	let { text, label }: CopyBlockProps = $props();
	let isCopied = $state(false);

	// the clipboard API needs HTTPS, which the Vita's page doesn't have
	const handleCopy = () => {
		const field = document.createElement('textarea');
		field.value = text;
		field.style.position = 'fixed';
		document.body.append(field);
		field.select();
		isCopied = document.execCommand('copy');
		field.remove();
		setTimeout(() => (isCopied = false), 1500);
	};
</script>

<div class="flex items-start bg-card">
	<pre
		class="min-w-0 flex-1 px-3 py-2.5 text-small leading-relaxed [overflow-wrap:anywhere] whitespace-pre-wrap"><code
			>{text}</code
		></pre>
	<button
		class="min-h-[44px] shrink-0 px-3 text-small text-muted hover:text-fg"
		aria-label="Copy {label}"
		onclick={handleCopy}
	>
		{isCopied ? 'Copied' : 'Copy'}
	</button>
</div>
