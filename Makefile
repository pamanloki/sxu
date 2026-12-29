PREFIX ?= /usr/local
BIN := target/release/sxu

.PHONY: all install uninstall test clean
all: $(BIN)

$(BIN): Cargo.toml $(wildcard src/*.rs)
	cargo build --release

install: $(BIN)
	install -Dm755 $(BIN) $(DESTDIR)$(PREFIX)/bin/sxu

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/sxu

test:
	cargo test

clean:
	cargo clean
