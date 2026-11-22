# file-collector

Download GNSS observation, navigation, orbit, and clock files from NASA CDDIS.

Set `EARTHDATA_USER`, `EARTHDATA_PASS`, `BASE_CDDIS_DATA`, and
`BASE_CDDIS_PRODUCTS` in the environment or a `.env` file. Then run:

```sh
file-collector --config config/base.json
```

The JSON file can set `start_date`, `end_date`, `station`, `types`, `output`,
`uncompress`, `disable_overrides`, and `jobs`. See [config/base.json](config/base.json)
for an example. Dates use `YYYY-MM-DD`; `types` is a list of `obs`, `nav`, `sp3`,
and/or `clk`. `jobs` must be a positive integer.

Built-in defaults are used for fields omitted from the JSON file. Explicit CLI
arguments override the JSON values. For example:

```sh
file-collector --config config/base.json --station NYAL00NOR --types obs clk --jobs 2 --no-uncompress
```

Use `--uncompress` or `--no-uncompress` to override the JSON boolean in either
direction. Use `--disable-overrides` or `--enable-overrides` for the same purpose
with existing files. Without a config file, provide `--start-date` and `--end-date`;
other settings use built-in defaults.
