import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	base: './',
	plugins: [tailwindcss(), svelte()],
	server: { host: '127.0.0.1' },
	build: { rollupOptions: { input: ['index.html', 'setup.html'] } }
});
