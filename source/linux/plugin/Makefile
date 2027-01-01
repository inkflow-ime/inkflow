# Run from source/linux/. Track the actual system and local headers used by the plugin.
.DELETE_ON_ERROR:
FCITX_HEADERS ?= /usr/include/Fcitx5
includes = $(addprefix -I$(FCITX_HEADERS)/,Core Config Utils Module)
stage = ../../build/linux/stage
common = -std=c++20 -Wall -Wextra -O2 -MD -MP -MF $@.d
core = -L$(stage) -linkflow_core -Wl,-z,origin,--enable-new-dtags,-rpath,'$$ORIGIN' -s
fcitx = -l:libFcitx5Core.so.7 -l:libFcitx5Config.so.6 -l:libFcitx5Utils.so.2

.PHONY: all force
all: $(stage)/libinkflow.so $(stage)/inkflow-lookup
ifneq ($(shell pkg-config --exists ibus-1.0 xkbcommon && echo yes),)
all: $(stage)/inkflow-ibus

$(stage)/inkflow-ibus: ibus/engine.cpp $(stage)/libinkflow_core.so plugin/Makefile $(stage)/compiler
	$(CXX) $(common) $$(pkg-config --cflags ibus-1.0 xkbcommon) $< -o $@ $(core) -lxcb $$(pkg-config --libs ibus-1.0 xkbcommon)
else
all:
	@echo "Skipping IBus (install libibus-1.0-dev and libxkbcommon-dev)" >&2
	@rm -f $(stage)/inkflow-ibus
endif

$(stage)/compiler: force
	@{ echo "$(CXX) $(FCITX_HEADERS)"; $(CXX) --version; } > $@.tmp
	@if cmp -s $@.tmp $@; then rm $@.tmp; else mv $@.tmp $@; fi

$(stage)/libinkflow.so: plugin/inkflow.cpp $(stage)/libinkflow_core.so plugin/Makefile $(stage)/compiler
	$(CXX) $(common) -fPIC -shared -fvisibility=hidden -Wl,-z,defs $(includes) $< -o $@ $(core) $(fcitx) -lxcb

$(stage)/inkflow-lookup: plugin/lookup.cpp $(stage)/libinkflow_core.so plugin/Makefile $(stage)/compiler
	$(CXX) $(common) $< -o $@ $(core)

-include $(stage)/libinkflow.so.d $(stage)/inkflow-lookup.d $(stage)/inkflow-ibus.d
