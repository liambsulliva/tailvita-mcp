import qrcode from 'qrcode-generator';

const QUIET = 4;
const PIXELS_PER_MODULE = 6;
const PANEL_CHROME = 168; // the heading, link, hints and padding above and below the code

export interface Qr {
	modules: number;
	pixels: number;
	path: string;
}

export const makeQr = (text: string): Qr => {
	const qr = qrcode(0, 'M');
	qr.addData(text);
	qr.make();
	const count = qr.getModuleCount();
	const cells = Array.from({ length: count * count }, (_, i) => i).filter((i) =>
		qr.isDark(Math.floor(i / count), i % count)
	);
	const modules = count + QUIET * 2;
	return {
		modules,
		pixels: modules * PIXELS_PER_MODULE,
		path: cells
			.map((i) => `M${(i % count) + QUIET} ${Math.floor(i / count) + QUIET}h1v1h-1z`)
			.join('')
	};
};

export const qrPanelSide = (text: string): number => makeQr(text).pixels + PANEL_CHROME;
