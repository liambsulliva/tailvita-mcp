import { mount } from 'svelte';
import App from './App.svelte';
import './app.css';
import { app } from './lib/app.svelte';

app.launch();
mount(App, { target: document.getElementById('app')! });
