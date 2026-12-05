### Changed

- OpenRouter provider whitelisting (`only`) in `flsh` and `pi` settings on desktop and phone now opens a searchable checklist dropdown that loads model endpoints automatically (or OpenRouter's full provider catalog for vendor wildcards).

### Fixed

- Fixed `List providers` hanging on desktop due to missing rustls crypto provider initialization (`beep_proto::https::client()`).
