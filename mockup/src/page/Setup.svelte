<script lang="ts">
	import { LAN_IP, TAILNET_NAME, isServingSetup, vita } from '../lib/vita.svelte';
	import CopyBlock from './CopyBlock.svelte';
	import PageSwitches from './PageSwitches.svelte';
	import Step from './Step.svelte';

	const RELEASE = 'https://github.com/devnoname120/vitacompanion/releases/download/1.08';
	const MCP_CONFIG = JSON.stringify(
		{
			mcpServers: {
				vita: {
					command: 'node',
					args: ['/path/to/tailvita-mcp/vitacompanion-slim/tools/mcp-server.ts'],
					env: { VITA_TAILNET_HOST: TAILNET_NAME }
				}
			}
		},
		null,
		2
	);

	let isShowingSteps = $state(false);
	const isOnline = $derived(isServingSetup());
	// the last answer stays on the page while the Vita is off
	let seen = $state({ hasFiles: false, hasConfig: false, isCompanionRunning: false });

	$effect(() => {
		if (!isOnline) return;
		const { hasFiles, hasConfig, isCompanionRunning } = vita;
		seen = { hasFiles, hasConfig, isCompanionRunning };
	});

	const isInstalled = $derived(seen.isCompanionRunning);
	const hasFailed = $derived(isOnline && vita.setup === 'restarting' && !vita.isCompanionRunning);
	const mark = (isDone: boolean) => (isDone ? 'Done' : undefined);
</script>

<div class="flex min-h-dvh flex-col text-meta leading-normal">
	<main class="mx-auto w-full max-w-[560px] flex-1 px-4 py-6">
		<header class="sticky top-0 z-10 flex flex-wrap justify-between gap-x-4 bg-bg py-2">
			<h1 class="font-bold">{isInstalled ? 'Connect a computer' : 'Set up VitaCompanion'}</h1>
			<p class="text-muted" role="status">
				{isOnline ? 'Vita connected' : 'Vita offline, so keep this tab open'}
			</p>
		</header>

		{#if isInstalled}
			<ol>
				<Step number={1} title="Share VitaCompanion" mark={mark(vita.isShared)}>
					<p>Turn it on in Tailvita-MCP, and open the app once after each restart.</p>
				</Step>
				<Step number={2} title="Put the computer on your tailnet">
					<p><a class="underline" href="https://tailscale.com/download">Install Tailscale</a></p>
				</Step>
				<Step number={3} title="Get the MCP server">
					<CopyBlock
						label="the clone command"
						text="git clone https://github.com/liambsulliva/tailvita-mcp"
					/>
					<p>It needs Node 22.18 or newer.</p>
				</Step>
				<Step number={4} title="Add it to your agent's MCP settings">
					<CopyBlock label="the MCP settings" text={MCP_CONFIG} />
				</Step>
			</ol>
			<button
				class="min-h-[44px] text-muted underline hover:text-fg"
				aria-expanded={isShowingSteps}
				onclick={() => (isShowingSteps = !isShowingSteps)}
			>
				{isShowingSteps ? 'Hide' : 'Show'} install and undo steps
			</button>
		{:else}
			<p class="py-2">Anyone on your Wi-Fi can control the Vita while this is installed.</p>
			{#if hasFailed}
				<p class="py-2 font-bold" role="alert">
					VitaCompanion isn't running, so {vita.hasFiles
						? vita.hasConfig
							? 'copy both files again'
							: 'check step 4'
						: 'check step 3'} and restart.
				</p>
			{/if}
		{/if}

		{#if !isInstalled || isShowingSteps}
			<ol>
				<Step number={1} title="Back up config.txt">
					<p>
						In VitaShell, copy <code>ux0:tai/config.txt</code> somewhere safe, or
						<code>ur0:tai/config.txt</code> if that one doesn't exist.
					</p>
				</Step>
				<Step number={2} title="Download VitaCompanion 1.08">
					<ul>
						{#each ['vitacompanion_kernel.skprx', 'vitacompanion.suprx'] as file (file)}
							<li>
								<a class="inline-flex min-h-[36px] items-center underline" href="{RELEASE}/{file}">
									{file}
								</a>
							</li>
						{/each}
					</ul>
				</Step>
				<Step number={3} title="Copy both files to ur0:tai" mark={mark(seen.hasFiles)}>
					<p>Press SELECT in VitaShell, then connect from a computer.</p>
					<CopyBlock label="the FTP address" text="ftp://{LAN_IP}:1337" />
				</Step>
				<Step number={4} title="Add them to the same config.txt" mark={mark(seen.hasConfig)}>
					<p>Under <code>*KERNEL</code></p>
					<CopyBlock label="the kernel line" text="ur0:tai/vitacompanion_kernel.skprx" />
					<p>Under <code>*main</code></p>
					<CopyBlock label="the main line" text="ur0:tai/vitacompanion.suprx" />
				</Step>
				<Step number={5} title="Screenshot this in case the Vita won't start">
					<ul class="flex list-disc flex-col gap-1 pl-4">
						<li>With Enso, turn it off and hold L while it starts.</li>
						<li>With h-encore, hold R while opening it, then hold L while leaving its menu.</li>
						<li>Put your backup of config.txt back and restart.</li>
					</ul>
				</Step>
				<Step number={6} title="Restart the Vita">
					<p>
						Press × Restart Vita under the QR code, then open the same app again. With h-encore, run
						that first.
					</p>
				</Step>
			</ol>
		{/if}
	</main>
	<PageSwitches />
</div>
