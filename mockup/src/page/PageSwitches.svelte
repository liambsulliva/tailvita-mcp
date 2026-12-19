<script lang="ts">
	import { vita } from '../lib/vita.svelte';

	const handleOnline = () => {
		const isOn = vita.service === 'running';
		vita.service = isOn ? 'stopped' : 'running';
		if (!isOn) {
			vita.power = 'on';
			if (vita.setup === 'none') vita.setup = 'guide';
		}
	};
</script>

<div class="border-t border-line bg-card px-4 py-3 text-small text-muted sm:px-8">
	<p class="text-fg">Mockup switches, not part of the page.</p>
	<ul class="flex flex-wrap gap-x-4">
		<li>
			<button class="py-1 hover:text-fg" onclick={handleOnline}>
				Vita <span class="text-fg">{vita.service === 'running' ? 'on' : 'off'}</span>
			</button>
		</li>
		<li>
			<button class="py-1 hover:text-fg" onclick={() => (vita.hasFiles = !vita.hasFiles)}>
				Files <span class="text-fg">{vita.hasFiles ? 'in ur0:tai' : 'missing'}</span>
			</button>
		</li>
		<li>
			<button class="py-1 hover:text-fg" onclick={() => (vita.hasConfig = !vita.hasConfig)}>
				config.txt <span class="text-fg">
					{vita.hasConfig ? 'loads them' : "doesn't load them"}
				</span>
			</button>
		</li>
		<li>
			<button
				class="py-1 hover:text-fg"
				onclick={() => {
					vita.isCompanionRunning = !vita.isCompanionRunning;
					vita.setup = vita.isCompanionRunning ? 'done' : 'restarting';
				}}
			>
				VitaCompanion
				<span class="text-fg">{vita.isCompanionRunning ? 'running' : 'not running'}</span>
			</button>
		</li>
		<li>
			<button class="py-1 hover:text-fg" onclick={() => (vita.isShared = !vita.isShared)}>
				Sharing <span class="text-fg">{vita.isShared ? 'on' : 'off'}</span>
			</button>
		</li>
	</ul>
</div>
