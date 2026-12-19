// Boot for the Crtalo web viewer page. External (not inline) because the service
// serves the shell with `script-src 'self'` — no inline scripts are ever run.
import init, { web_load_file as webLoadFile, live_open, live_message, live_close } from './app.js';

window.webLoadFile = webLoadFile;
// The live-socket bridge (in the wasm bundle's inline JS) reports through here,
// since its snippet module cannot import the bundle's own exports.
window.__crtaloLiveHandlers = { open: live_open, message: live_message, close: live_close };
// Local verification hook: ?backend=webgl hides WebGPU so Rune takes its WebGL2 path.
if (new URLSearchParams(location.search).get('backend') === 'webgl' && 'gpu' in navigator) {
    Object.defineProperty(navigator, 'gpu', { value: undefined, configurable: true });
}
try {
    await init();
    document.querySelector('#status')?.remove();
} catch (error) {
    const status = document.querySelector('#status');
    if (status) status.textContent = String(error);
    console.error(error);
}
