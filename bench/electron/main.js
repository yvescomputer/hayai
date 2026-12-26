const { app, BrowserWindow, Menu } = require('electron');
Menu.setApplicationMenu(null);
const scene = process.argv.find(a => a.startsWith('scene='));
app.whenReady().then(() => {
  const w = new BrowserWindow({ width: 1280, height: 860, backgroundColor: '#0D0E11', show: true, webPreferences: { spellcheck: false } });
  if (scene) w.loadFile('scenes.html', { search: `${scene}&share=${process.env.SHARE || 20}` });
  else w.loadFile('index.html', { search: process.env.STILL ? 'still' : '' });
});
app.on('window-all-closed', () => app.quit());
if (process.env.GPUINFO) setTimeout(() => console.error(JSON.stringify(app.getGPUFeatureStatus())), 900);
