import { SETUP_URL, SIGN_IN_URL, isReadyToRestart, resetVita, vita } from './vita.svelte';

export type Button = 'up' | 'down' | 'cross' | 'circle' | 'ps';
export type RowId = 'signin' | 'companion' | 'connect' | 'signout' | 'stop' | 'start' | 'restart';
type Ask = 'share' | 'restart' | 'signout' | 'stop' | 'setup';

export interface Row {
	id: RowId;
	label: string;
	value?: string;
}

export type Overlay =
	| { kind: 'signin' }
	| { kind: 'code'; title: string; verb: string }
	| { kind: 'ask'; action: Ask; title: string; note?: string; verb: string }
	| { kind: 'notice'; title: string; note: string };

const START_MS = 1500;
const RESTART_MS = 2500;

class App {
	index = $state(0);
	overlay = $state<Overlay | null>(null);
	readonly signInUrl = SIGN_IN_URL;
	readonly setupUrl = SETUP_URL;
	private timer: ReturnType<typeof setTimeout> | undefined;
	private afterSignIn: (() => void) | null = null;

	status = $derived.by((): { title: string; note?: string } => {
		if (!vita.isFirmwareSupported) return { title: "Firmware 3.74 isn't supported" };
		if (vita.isUpdatePending) return { title: 'Restart the Vita to finish updating' };
		if (!vita.isWifiOn) return { title: 'Wi-Fi is off' };
		if (vita.service === 'failed')
			return { title: "Tailnet MCP didn't start", note: 'Restart the Vita, then try again.' };
		if (vita.service === 'stopped') return { title: 'Stopped' };
		if (vita.service === 'starting') return { title: 'Connecting…' };
		if (vita.hasExpired) return { title: 'Sign-in expired' };
		if (!vita.isSignedIn) return { title: 'Signed out' };
		if (vita.isOffline) return { title: 'Offline', note: "Tailscale doesn't answer." };
		return { title: 'Connected' };
	});

	isConnected = $derived(this.status.title === 'Connected');

	rows = $derived.by((): Row[] => {
		if (!vita.isFirmwareSupported) return [];
		if (vita.isUpdatePending) return [{ id: 'restart', label: 'Restart Vita' }];
		if (vita.service === 'starting' || !vita.isWifiOn) return [];
		if (vita.service !== 'running') return [{ id: 'start', label: 'Start' }];
		const companion: Row = {
			id: 'companion',
			label: 'VitaCompanion over Tailnet',
			value: vita.isShared ? 'On' : vita.isCompanionRunning ? 'Off' : 'Set up'
		};
		if (!vita.isSignedIn) return [{ id: 'signin', label: 'Sign in' }, companion];
		return [
			companion,
			...(vita.isShared ? [{ id: 'connect', label: 'Connect a computer' } as Row] : []),
			...(vita.isOffline ? [] : [{ id: 'signout', label: 'Sign out' } as Row]),
			{ id: 'stop', label: 'Stop' }
		];
	});

	launch(): void {
		clearTimeout(this.timer);
		vita.power = 'on';
		this.overlay = null;
		this.index = 0;
		if (vita.isFirmwareSupported && vita.isWifiOn && !vita.isUpdatePending) this.start();
	}

	reset(): void {
		resetVita();
		this.launch();
	}

	start(): void {
		if (vita.service === 'running') return this.continueSetup();
		vita.service = 'starting';
		this.timer = setTimeout(() => {
			vita.service = vita.willStart ? 'running' : 'failed';
			this.index = 0;
			if (vita.willStart) this.continueSetup();
		}, START_MS);
	}

	//* picks VitaCompanion setup up from the step saved on the card
	private continueSetup(): void {
		if (vita.setup === 'none') return;
		if (vita.isCompanionRunning) {
			vita.setup = 'done';
			if (vita.isShared) vita.setup = 'none';
			else this.withSignIn(() => this.askShare());
		} else if (vita.setup === 'restarting')
			this.overlay = {
				kind: 'ask',
				action: 'setup',
				title: "VitaCompanion isn't running",
				note: this.missing(),
				verb: 'Open setup'
			};
		else this.openSetup();
	}

	private missing(): string | undefined {
		if (!vita.hasFiles) return 'Its two files are missing from ur0:tai.';
		if (!vita.hasConfig) return "config.txt doesn't load both of its files.";
		return undefined;
	}

	private withSignIn(next: () => void): void {
		if (vita.isSignedIn) return next();
		this.afterSignIn = next;
		this.overlay = { kind: 'signin' };
	}

	approveSignIn(): void {
		vita.isSignedIn = true;
		vita.hasExpired = false;
		this.overlay = null;
		this.index = 0;
		const next = this.afterSignIn;
		this.afterSignIn = null;
		next?.();
	}

	private askShare(): void {
		this.overlay = {
			kind: 'ask',
			action: 'share',
			title: 'Share VitaCompanion over Tailnet?',
			note: 'Devices on your tailnet can then control this Vita without a password.',
			verb: 'Share'
		};
	}

	private openSetup(): void {
		vita.setup = 'guide';
		this.overlay = { kind: 'code', title: 'Set up VitaCompanion', verb: 'Restart Vita' };
	}

	private askRestart(): void {
		const note = this.missing();
		if (!isReadyToRestart() && note)
			this.overlay = { kind: 'notice', title: "VitaCompanion isn't ready", note };
		else
			this.overlay = {
				kind: 'ask',
				action: 'restart',
				title: 'Restart the Vita?',
				note: 'If it gets stuck starting, turn it off and hold L while it starts.',
				verb: 'Restart'
			};
	}

	private restart(): void {
		if (vita.setup === 'guide') vita.setup = 'restarting';
		Object.assign(vita, { service: 'stopped', hasFtp: false, isUpdatePending: false });
		vita.power = 'restarting';
		this.overlay = null;
		this.timer = setTimeout(() => {
			vita.isCompanionRunning = vita.willCompanionRun && isReadyToRestart();
			vita.power = 'home';
		}, RESTART_MS);
	}

	//* the service ends with the app unless sharing, FTP or setup still needs it
	private leave(): void {
		clearTimeout(this.timer);
		this.overlay = null;
		vita.power = 'home';
		if (!vita.isShared && !vita.hasFtp && vita.setup === 'none') vita.service = 'stopped';
	}

	runRow(id: RowId): void {
		if (id === 'signin') this.withSignIn(() => {});
		else if (id === 'start') this.start();
		else if (id === 'restart') this.restart();
		else if (id === 'connect') {
			vita.setup = 'done';
			this.overlay = { kind: 'code', title: 'Connect a computer', verb: 'Done' };
		} else if (id === 'signout')
			this.overlay = {
				kind: 'ask',
				action: 'signout',
				title: 'Sign out of Tailscale?',
				note: vita.isShared ? 'VitaCompanion sharing turns off too.' : undefined,
				verb: 'Sign out'
			};
		else if (id === 'stop') {
			const note = vita.hasFtp
				? 'FTP from VitDirStat stops too.'
				: vita.isShared
					? 'VitaCompanion is shared again when you start it.'
					: undefined;
			if (note)
				this.overlay = {
					kind: 'ask',
					action: 'stop',
					title: 'Stop Tailnet MCP?',
					note,
					verb: 'Stop'
				};
			else this.stop();
		} else if (vita.isShared) {
			vita.isShared = false;
		} else this.withSignIn(() => (vita.isCompanionRunning ? this.askShare() : this.openSetup()));
	}

	private stop(): void {
		Object.assign(vita, { service: 'stopped', hasFtp: false });
		this.index = 0;
	}

	confirm(): void {
		const o = this.overlay;
		if (!o || o.kind === 'signin') return;
		if (o.kind === 'notice') return this.dismiss();
		this.overlay = null;
		if (o.kind === 'code') {
			if (o.verb === 'Done') vita.setup = 'none';
			else this.askRestart();
		} else if (o.action === 'share') {
			vita.isShared = true;
			vita.setup = 'done';
			this.overlay = { kind: 'code', title: 'Connect a computer', verb: 'Done' };
		} else if (o.action === 'restart') this.restart();
		else if (o.action === 'setup') this.withSignIn(() => this.openSetup());
		else if (o.action === 'stop') this.stop();
		else {
			Object.assign(vita, { isSignedIn: false, isShared: false, hasFtp: false });
			this.index = 0;
		}
	}

	dismiss(): void {
		const o = this.overlay;
		this.overlay = null;
		if (!o) return;
		if (o.kind === 'notice' || (o.kind === 'ask' && o.action === 'restart'))
			return this.openSetup();
		if (o.kind === 'signin') this.afterSignIn = null;
		if (o.kind === 'code' || (o.kind === 'ask' && (o.action === 'share' || o.action === 'setup')))
			vita.setup = 'none';
	}

	press(btn: Button): void {
		if (vita.power === 'restarting') return;
		if (vita.power === 'home') {
			if (btn === 'cross') this.launch();
			return;
		}
		if (btn === 'ps') return this.leave();
		if (this.overlay) {
			if (btn === 'cross') this.confirm();
			else if (btn === 'circle') this.dismiss();
			return;
		}
		const count = this.rows.length;
		if (!count) return;
		if (btn === 'up') this.index = (this.index + count - 1) % count;
		else if (btn === 'down') this.index = (this.index + 1) % count;
		else if (btn === 'cross') this.runRow(this.rows[Math.min(this.index, count - 1)].id);
	}
}

export const app = new App();
