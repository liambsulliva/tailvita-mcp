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
	const mark = (isDone: boolean) => (isDone ? 'Done' : 'Not done yet');
</script>

<div class="flex min-h-dvh flex-col">
	<header class="sticky top-0 z-10 border-b border-line bg-bg">
		<p
			class="mx-auto w-full max-w-[720px] px-4 py-3 text-meta sm:px-8"
			role="status"
			aria-live="polite"
		>
			{#if isOnline}
				<span class="font-bold">Vita connected</span> <span class="text-muted">{LAN_IP}</span>
			{:else}
				<span class="font-bold">Vita offline.</span> Keep this tab open and it reconnects when the Vita
				is back.
			{/if}
		</p>
	</header>

	<main class="mx-auto w-full max-w-[720px] flex-1 px-4 pb-12 sm:px-8">
		<div class="flex flex-col gap-4 py-8 text-body leading-normal">
			{#if isInstalled}
				<h1 class="text-title leading-tight font-bold tracking-[-0.03em] sm:text-display">
					Connect a computer
				</h1>
			{:else}
				<h1 class="text-title leading-tight font-bold tracking-[-0.03em] sm:text-display">
					Set up VitaCompanion
				</h1>
				<p>
					VitaCompanion is a plugin that lets an AI agent press buttons, move files and install apps
					on this Vita.
				</p>
				<p class="border border-fg px-4 py-3">
					It has no password, so anyone on your Wi-Fi can control the Vita and change its files
					while it's installed.
				</p>
				{#if hasFailed}
					<p class="border border-fg px-4 py-3" role="alert">
						<span class="font-bold">VitaCompanion isn't running.</span>
						{#if !vita.hasFiles}Check step 3, then restart again.
						{:else if !vita.hasConfig}Check step 4, then restart again.
						{:else}Copy both files again, then restart.{/if}
					</p>
				{/if}
			{/if}
		</div>

		{#if isInstalled}
			<ol>
				<Step number={1} title="Share it" mark={vita.isShared ? 'Done' : 'Not done yet'}>
					<p>In Tailnet MCP on the Vita, turn on VitaCompanion over Tailnet.</p>
					<p>After the Vita restarts, open Tailnet MCP once to share it again.</p>
				</Step>
				<Step number={2} title="Put the computer on your tailnet">
					<p>
						<a class="underline" href="https://tailscale.com/download">Install Tailscale</a> and sign
						in with the account you used for the Vita.
					</p>
				</Step>
				<Step number={3} title="Get the MCP server">
					<p>It needs Node 22.18 or newer.</p>
					<CopyBlock
						label="the clone command"
						text="git clone https://github.com/liambsulliva/tailvita-mcp"
					/>
				</Step>
				<Step number={4} title="Add it to your AI agent">
					<p>Paste this into the agent's MCP settings, with the path to your copy.</p>
					<CopyBlock label="the MCP settings" text={MCP_CONFIG} />
				</Step>
			</ol>
			<button
				class="min-h-[44px] text-meta text-muted underline hover:text-fg"
				aria-expanded={isShowingSteps}
				onclick={() => (isShowingSteps = !isShowingSteps)}
			>
				{isShowingSteps ? 'Hide' : 'Show'} the install steps and how to undo them
			</button>
		{/if}

		{#if !isInstalled || isShowingSteps}
			<ol>
				<Step number={1} title="Back up your plugin list">
					<p>
						In VitaShell, copy <code>ur0:tai/config.txt</code> to <code>ux0:</code>. If
						<code>ux0:tai/config.txt</code> exists, the Vita reads that one instead, so back up and edit
						that one.
					</p>
				</Step>
				<Step number={2} title="Download both files">
					<ul class="flex flex-col">
						{#each ['vitacompanion_kernel.skprx', 'vitacompanion.suprx'] as file (file)}
							<li>
								<a
									class="inline-flex min-h-[44px] items-center break-all underline"
									href="{RELEASE}/{file}"
								>
									{file}
								</a>
							</li>
						{/each}
					</ul>
					<p>Both are from VitaCompanion 1.08, the version tested with Tailnet MCP.</p>
				</Step>
				<Step number={3} title="Copy them to ur0:tai" mark={mark(seen.hasFiles)}>
					<p>
						In VitaShell, press SELECT to start FTP, then connect to this address from a computer.
					</p>
					<CopyBlock label="the FTP address" text="ftp://{LAN_IP}:1337" />
				</Step>
				<Step number={4} title="Add them to config.txt" mark={mark(seen.hasConfig)}>
					<p>Put this line under <code>*KERNEL</code>.</p>
					<CopyBlock label="the kernel line" text="ur0:tai/vitacompanion_kernel.skprx" />
					<p>Put this one under <code>*main</code>.</p>
					<CopyBlock label="the main line" text="ur0:tai/vitacompanion.suprx" />
				</Step>
				<Step number={5} title="Know how to undo it">
					<p>
						If the Vita doesn't start after the restart, this page goes offline with it, so take a
						screenshot of this step first.
					</p>
					<ul class="flex list-disc flex-col gap-2 pl-5">
						<li>
							<span class="font-bold">With Enso,</span> turn it off, then hold L while it starts.
						</li>
						<li>
							<span class="font-bold">With h-encore,</span> hold R while opening it, then hold L while
							leaving its menu.
						</li>
					</ul>
					<p>
						The Vita then starts without plugins. In VitaShell, copy your backup over
						<code>config.txt</code> and restart.
					</p>
				</Step>
				<Step number={6} title="Restart the Vita">
					<p>
						Go back to the app that showed the QR code and press × Restart Vita. With h-encore, open
						it again after the restart.
					</p>
					<p>Then open the same app again to finish.</p>
				</Step>
			</ol>
		{/if}
	</main>
	<PageSwitches />
</div>
