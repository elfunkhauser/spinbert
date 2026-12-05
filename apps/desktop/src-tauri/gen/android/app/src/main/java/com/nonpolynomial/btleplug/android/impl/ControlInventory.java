package com.nonpolynomial.btleplug.android.impl;

import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.UUID;
import java.util.function.Function;

final class ControlInventory {
    private static final Set<UUID> CONTROL = new HashSet<>();
    static {
        for (String id : Arrays.asList("2ad9", "2ad6", "2ad5", "2acc", "2ad8", "2ada")) {
            CONTROL.add(UUID.fromString("0000" + id + "-0000-1000-8000-00805f9b34fb"));
        }
    }

    static <T> void check(UUID requested, List<T> characteristics, Function<T, UUID> uuid) {
        if (!CONTROL.contains(requested)) return;
        Set<UUID> seen = new HashSet<>();
        for (T characteristic : characteristics) {
            UUID id = uuid.apply(characteristic);
            if (CONTROL.contains(id) && !seen.add(id)) {
                throw new IllegalStateException("Duplicate FTMS control characteristic");
            }
        }
    }
}
