export const LAN_IP = '192.168.4.37';
export const TAILNET_NAME = 'vita.tailnet-name.ts.net';
export const TAILNET_IP = '100.64.0.7';
export const SETUP_URL = `http://${LAN_IP}:8080`;
export const SIGN_IN_URL = 'https://login.tailscale.com/a/1a2b3c4d5e6f';

const KEY = 'tailnet-mcp-mockup';

const DEFAULTS = {
	power: 'on' as 'on' | 'restarting' | 'home',
	service: 'stopped' as 'stopped' | 'starting' | 'running' | 'failed',
	isSignedIn: false,
	hasExpired: false,
	isWifiOn: true,
	isOffline: false,
	isFirmwareSupported: true,
	isUpdatePending: false,
	willStart: true,
	hasFtp: false,
	isCompanionRunning: false,
	willCompanionRun: true,
	hasFiles: false,
	hasConfig: false,
	isShared: false,
	setup: 'none' as 'none' | 'guide' | 'restarting' | 'done'
};

type Vita = typeof DEFAULTS;

const saved = localStorage.getItem(KEY);
export const hasSavedVita = saved !== null;
export const vita: Vita = $state({ ...DEFAULTS, ...JSON.parse(saved ?? '{}') });

export const resetVita = () => Object.assign(vita, DEFAULTS);

export const isServingSetup = () =>
	vita.power !== 'restarting' &&
	vita.service === 'running' &&
	vita.isWifiOn &&
	vita.setup !== 'none';

export const isReadyToRestart = () => vita.hasFiles && vita.hasConfig;

// the Vita screen and the setup page stay in step across two tabs
$effect.root(() => {
	$effect(() => localStorage.setItem(KEY, JSON.stringify(vita)));
});
window.addEventListener('storage', (e) => {
	if (e.key === KEY && e.newValue) Object.assign(vita, JSON.parse(e.newValue));
});
