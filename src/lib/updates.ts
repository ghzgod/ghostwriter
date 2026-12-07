/**
 * Whether a release feed exists for the app to update from. While there is no
 * update server (src-tauri/tauri.conf.json has an empty updater endpoint list),
 * the update switches do nothing, so their rows stay hidden. Flip this to true
 * once a release feed is configured.
 */
export const UPDATES_AVAILABLE = false;
