import { mount } from 'svelte';

import App from './App.svelte';
import { theme } from '$lib/stores/theme.svelte';
import './app.css';

// The page stays hidden until `data-theme` exists (see app.css), so write it before anything is mounted.
theme.apply();
theme.start();

mount(App, { target: document.getElementById('app')! });
