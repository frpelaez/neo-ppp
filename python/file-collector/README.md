# file-collector

Download GNSS observation, navigation, orbit, and clock files from NASA CDDIS.

Set `EARTHDATA_USER`, `EARTHDATA_PASS`, `BASE_CDDIS_DATA`, and
`BASE_CDDIS_PRODUCTS` in the environment or a `.env` file. From
`python/file-collector`, run:

```sh
file-collector --config config/base.json
```

The JSON file can set `start_date`, `end_date`, `station`, `types`, `output`,
`uncompress`, `disable_overrides`, `jobs`, and `max_retries`. See [config/base.json](config/base.json)
for an example. Dates use `YYYY-MM-DD`; `types` is a list of `obs`, `nav`, `sp3`,
and/or `clk`. `jobs` must be a positive integer. `max_retries` is the number of
additional attempts after a transient failure; it defaults to 3, and 0 disables
retries. Retries use short exponential delays for network errors, HTTP 429, and
server errors. Authentication errors, missing files (HTTP 404), and HTML
responses are not retried.
Compressed downloads are checked before they replace an existing file; a corrupt
gzip stream is retried.

Built-in defaults are used for fields omitted from the JSON file. Explicit CLI
arguments override the JSON values. For example:

```sh
file-collector --config config/base.json --station NYAL00NOR --types obs clk --jobs 2 --max-retries 5 --no-uncompress
```

Use `--uncompress` or `--no-uncompress` to override the JSON boolean in either
direction. Use `--disable-overrides` or `--enable-overrides` for the same purpose
with existing files. Without a config file, provide `--start-date` and `--end-date`;
other settings use built-in defaults.
