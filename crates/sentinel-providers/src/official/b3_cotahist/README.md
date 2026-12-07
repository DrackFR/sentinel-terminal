# B3 COTAHIST connector

Parses B3's fixed-width historical quote files (`COTAHIST_A*/M*/D*`, 245-byte records)
into raw OHLCV bars (Rule D3).

## Compliance: manual import is the default

B3's terms forbid automated collection of data from its website
(PersonalBB port audit P-04). The connector therefore **never downloads anything by
default**:

- **Manual import (default).** The user downloads the archive from B3's site in a
  browser and imports it with `B3Cotahist::import_file(path, query)` or
  `B3Cotahist::import_bytes(bytes, query)`. Then call `transform_data` /
  `B3Cotahist::bars_by_figi`.
- **Automated download (explicit opt-in).** It is enabled only when the config flag
  is set:

  ```rust
  B3Cotahist::with_config(gateway, CotahistConfig {
      allow_automated_download: true, // opt-in: the user accepts B3's terms
      base_url: DEFAULT_BASE_URL.to_owned(), // or a mirror
  })
  ```

  Without the flag, `extract_raw` fails with `ProviderError::InvalidConfig` and
  `download_request` returns `None`. No request is ever built for
  `bvmf.bmfbovespa.com.br`.

Flag name: **`CotahistConfig::allow_automated_download`** (default `false`).
