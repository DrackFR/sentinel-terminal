# Run v0.1 (debug build, Dev profile)

1. From the repo root: `powershell -ExecutionPolicy Bypass -File tools\run-v01.ps1`. This builds the host and the app in debug, puts `sentinel-host.exe` and `duckdb.dll` next to `sentinel-desktop.exe`, and launches the app. Use `-NoBuild` to relaunch without building again. The app keeps its data in the per-checkout Dev profile; the script never touches production data.
2. Open **KEYS**: press `` ` `` (or `Ctrl+K`), type `KEYS`, then press Enter. Enter a vault passphrase and click Unlock. The first passphrase you enter creates the vault.
3. Paste your **brapi** token in "Brazil equities (brapi)" and your **Tiingo** API key in "US equities (Tiingo)", then click Save. A key is never shown again.
4. Type `PETR4 B3 G` for the B3 daily chart and `AAPL US G` for the US one. `PETR4 B3 DES` shows the same last close.
5. Type `QM`, then type `PETR4 B3 VALE3 B3 AAPL US` in the add field at the top and press Enter. Each row needs its exchange (`B3` or `US`). Each row then fills with its last close, change and volume, marked `*` (end of day). A row that cannot be fetched names the reason under the toolbar.
6. If a message says your brapi plan does not include unadjusted prices, that plan cannot store Brazilian history. Use a plan with raw prices.
