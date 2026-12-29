# sxu

Small TUI for runit services on Void Linux.

```sh
make && sudo make install
sxu
```

It asks for `sudo` (or `doas`) once, because runit state is readable by root only.

`space` enable/disable · `enter` start/stop · `R` restart · `l` log/script · `/` search · `1 2 3` Enabled/Down/All · `?` help · `q` quit

Logs come from the service's `svlogd` directory, otherwise from socklog.


## Keys shared by vx, gx, tx and sxu

| key | does |
| --- | --- |
| `j` `k` / arrows | move |
| `tab`, `1` `2` `3` | change view |
| `/` | search |
| `enter` | main action |
| `r` | refresh |
| `?` | all keys |
| `esc` | back / clear |
| `q` | quit |
