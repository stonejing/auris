// Points the download links at the installer of the latest GitHub release. When the API can't be reached or
// refuses (it allows 60 requests an hour per address) they keep linking to the releases page.
fetch("https://api.github.com/repos/stonejing/auris/releases/latest")
  .then((r) => (r.ok ? r.json() : Promise.reject(r.status)))
  .then((release) => {
    const exe = release.assets.find((a) => a.name.endsWith("-setup.exe"));
    if (!exe) return;
    const sizeMb = (exe.size / 1024 / 1024).toFixed(1);
    const date = release.published_at.slice(0, 10);
    for (const a of document.querySelectorAll("[data-download]")) a.href = exe.browser_download_url;
    for (const el of document.querySelectorAll("[data-version]"))
      el.textContent = `${release.tag_name} · Windows x64 · ${sizeMb} MB · ${date}`;
  })
  .catch(() => {});
