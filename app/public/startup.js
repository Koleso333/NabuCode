try {
  const saved = JSON.parse(localStorage.getItem("alwaysend-startup") || localStorage.getItem("alwaysend-theme") || "{}");
  const dark = saved.mode === "dark" || (saved.mode !== "light" && matchMedia("(prefers-color-scheme: dark)").matches);
  const root = document.documentElement;
  root.dataset.mode = dark ? "dark" : "light";
  if (saved.mode !== "system" && saved.chrome) root.style.setProperty("--splash", saved.chrome);
} catch {}
