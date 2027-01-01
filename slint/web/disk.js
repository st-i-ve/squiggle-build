// The files of the app, in the browser's own database. See notes-model/src/os/disk.rs.

const NAME = "squiggle", STORE = "files";
let base = null, files = [], problem, gone = false;

const done = (request) => new Promise((resolve, reject) => {
  request.onsuccess = () => resolve(request.result);
  request.onerror = () => reject(request.error);
});

export async function open() {
  try {
    const request = indexedDB.open(NAME, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(STORE);
    base = await done(request);
    const store = base.transaction(STORE).objectStore(STORE);
    const [names, all] = await Promise.all([done(store.getAllKeys()), done(store.getAll())]);
    files = names.map((name, i) => [name, all[i].time, all[i].bytes]);
    // So that the browser does not clear it when its disk fills up. Not every browser asks.
    navigator.storage?.persist?.();
  } catch (error) {
    files = [];
    base = null;
    problem = `this browser does not let the app keep anything (${error?.message ?? error})`;
  }
}

globalThis.squiggleDisk = {
  take() {
    const all = files;
    files = [];
    return all;
  },
  problem: () => problem,
  forget() {
    const change = base.transaction(STORE, "readwrite", { durability: "strict" });
    change.objectStore(STORE).clear();
    gone = true; // The page saves once more when it is left.
    change.oncomplete = () => location.reload();
  },
  keep(puts, old, tell) {
    if (gone) return;
    try {
      const change = base.transaction(STORE, "readwrite", { durability: "strict" });
      const store = change.objectStore(STORE);
      for (const [name, time, bytes] of puts) store.put({ time, bytes }, name);
      for (const name of old) store.delete(name);
      change.oncomplete = () => tell(undefined);
      change.onabort = () => tell(String(change.error?.message ?? change.error));
    } catch (error) {
      tell(String(error));
    }
  },
};
