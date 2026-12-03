# Included from the root Makefile:  include mk/kiro.mk
# Checks of the kiro-integration spec (REQ-K-02..K-09). Uses $(PYTHON) from mk/ssot.mk.
CARGO ?= cargo

.PHONY: kiro-check kiro-test
kiro-check:            ## CI: .kiro committed, spec-first, Kiro config, sandbox spec bytes, GO-15 model properties
	$(PYTHON) scripts/check-kiro-dir.py
	$(PYTHON) scripts/check-spec-first.py
	$(PYTHON) scripts/check-kiro-config.py
	$(PYTHON) scripts/gen-sandbox-openapi.py --check
	$(PYTHON) scripts/pbt-reference/properties.py --cases 300

kiro-test:             ## wg-gate, wg-mcp and the GO-15 differentials (needs Python 3 on PATH)
	$(CARGO) test -p graft-ir -p tokenizer -p wg-gate -p wg-mcp
	$(CARGO) clippy -p wg-gate -p wg-mcp --lib --bins --tests -- -D warnings
