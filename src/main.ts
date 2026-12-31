import '../design-system/fonts.css'
import './utilities.css'
import { mount } from 'svelte'
import FirstRun from './FirstRun.svelte'

if (/Windows/.test(navigator.userAgent)) document.documentElement.dataset.desktopPlatform = 'windows'
mount(FirstRun, { target: document.querySelector('#app')! })
