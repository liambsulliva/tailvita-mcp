import { mount } from 'svelte';
import Setup from './page/Setup.svelte';
import { hasSavedVita, vita } from './lib/vita.svelte';
import './setup.css';

if (!hasSavedVita) Object.assign(vita, { service: 'running', isSignedIn: true, setup: 'guide' });
mount(Setup, { target: document.getElementById('app')! });
