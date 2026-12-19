<script lang="ts">
	import { app } from '../lib/app.svelte';
	import { vita } from '../lib/vita.svelte';

	type Flag = {
		[K in keyof typeof vita]: (typeof vita)[K] extends boolean ? K : never;
	}[keyof typeof vita];

	const SWITCHES: [Flag, string, string, string][] = [
		['hasFiles', 'VitaCompanion files', 'in ur0:tai', 'missing'],
		['hasConfig', 'config.txt', 'loads them', "doesn't load them"],
		['willCompanionRun', 'After a restart, VitaCompanion', 'runs', "doesn't run"],
		['isCompanionRunning', 'VitaCompanion', 'running', 'not running'],
		['hasFtp', 'VitDirStat FTP session', 'open', 'none'],
		['isWifiOn', 'Wi-Fi', 'on', 'off'],
		['isOffline', 'Tailscale', "doesn't answer", 'answers'],
		['willStart', 'Service', 'starts', "doesn't start"],
		['isFirmwareSupported', 'Firmware', '3.65', '3.74'],
		['isUpdatePending', 'Update', 'needs a restart', 'none waiting']
	];

	const handleSwitch = (key: Flag) => {
		vita[key] = !vita[key];
		app.index = 0;
		if (['isWifiOn', 'isFirmwareSupported', 'willStart', 'isUpdatePending'].includes(key)) {
			vita.service = 'stopped';
			app.launch();
		}
	};

	const handleExpire = () => {
		app.overlay = null;
		Object.assign(vita, { isSignedIn: false, hasExpired: true });
	};
</script>

<div class="flex flex-col gap-1">
	<p class="text-meta text-fg">Mockup switches, not part of the app.</p>
	<ul class="flex flex-wrap gap-x-4 gap-y-1">
		{#each SWITCHES as [key, label, on, off] (key)}
			<li>
				<button class="hover:text-fg" onclick={() => handleSwitch(key)}>
					{label} <span class="text-fg">{vita[key] ? on : off}</span>
				</button>
			</li>
		{/each}
	</ul>
	<ul class="flex flex-wrap gap-x-4 gap-y-1 text-fg underline">
		{#if app.overlay?.kind === 'signin'}
			<li><button onclick={() => app.approveSignIn()}>Approve the sign-in</button></li>
		{/if}
		{#if vita.isSignedIn}
			<li><button onclick={handleExpire}>Let the sign-in expire</button></li>
		{/if}
		{#if vita.power === 'on'}
			<li><button onclick={() => app.press('ps')}>Close the app</button></li>
		{/if}
		<li><a href="./setup.html" target="_blank">Open the setup page</a></li>
		<li><button onclick={() => app.reset()}>Start over</button></li>
	</ul>
</div>
