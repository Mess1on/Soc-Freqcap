# SPDX-License-Identifier: GPL-3.0-or-later
CC ?= cc
OUT ?= out
CFLAGS ?= -O2 -Wall -Wextra -Werror
LDFLAGS ?= -static -Wl,-z,max-page-size=16384
SOURCE = ktufps.c fps_proc.c fps_symbols.c fps_trace.c fps_bpf.c fps_sample.c
HEADERS = fps_probe.h fps_sample.h version.h

.PHONY: all test
all: $(OUT)/ktufps

$(OUT)/ktufps: $(SOURCE) $(HEADERS)
	mkdir -p $(@D)
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $(SOURCE)

$(OUT)/test_ktufps: tests/test_ktufps.c fps_proc.c fps_symbols.c fps_sample.c $(HEADERS)
	mkdir -p $(@D)
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $(filter %.c,$^)

test: $(OUT)/ktufps $(OUT)/test_ktufps
	$(OUT)/test_ktufps
	@set -eu; r=0; $(OUT)/ktufps 2147483647 3 --auto --result > $(OUT)/result.test 2>$(OUT)/result.stderr || r=$$?; \
	test "$$r" = 1; test "$$(wc -l < $(OUT)/result.test)" = 12; \
	rg -x 'state=exited' $(OUT)/result.test; rg -x 'fps=' $(OUT)/result.test
	@r=0; $(OUT)/ktufps 1 0 --result >/dev/null 2>&1 || r=$$?; test "$$r" = 2
