const DB_NAME = "worksinan-appearance-db";
const STORE_NAME = "wallpapers";
const WALLPAPER_KEY = "custom-bg";
const FALLBACK_KEY = "worksinan.wallpaper.fallback";

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = window.indexedDB.open(DB_NAME, 1);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(STORE_NAME)) {
        db.createObjectStore(STORE_NAME);
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("无法打开背景图存储"));
  });
}

export async function saveCustomWallpaper(dataUrl: string): Promise<void> {
  try {
    const db = await openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).put(dataUrl, WALLPAPER_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("保存背景图失败"));
    });
    db.close();
  } catch {
    localStorage.setItem(FALLBACK_KEY, dataUrl);
  }
}

export async function loadCustomWallpaper(): Promise<string | null> {
  try {
    const db = await openDb();
    const result = await new Promise<string | null>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readonly");
      const req = tx.objectStore(STORE_NAME).get(WALLPAPER_KEY);
      req.onsuccess = () => resolve(typeof req.result === "string" ? req.result : null);
      req.onerror = () => reject(req.error ?? new Error("读取背景图失败"));
    });
    db.close();
    if (result) return result;
  } catch {
    // 回退到 localStorage
  }
  return localStorage.getItem(FALLBACK_KEY);
}

export async function clearCustomWallpaper(): Promise<void> {
  try {
    const db = await openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).delete(WALLPAPER_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("清除背景图失败"));
    });
    db.close();
  } catch {
    // 忽略
  }
  localStorage.removeItem(FALLBACK_KEY);
}

const MAX_FILE_BYTES = 20 * 1024 * 1024;

export function readImageFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    if (!file.type.startsWith("image/")) {
      reject(new Error("请选择图片文件（支持 JPG、PNG、WebP、GIF）"));
      return;
    }
    if (file.size > MAX_FILE_BYTES) {
      reject(new Error("背景图片不能超过 20 MB"));
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        resolve(reader.result);
      } else {
        reject(new Error("读取图片内容失败"));
      }
    };
    reader.onerror = () => reject(new Error("读取图片文件失败"));
    reader.readAsDataURL(file);
  });
}
