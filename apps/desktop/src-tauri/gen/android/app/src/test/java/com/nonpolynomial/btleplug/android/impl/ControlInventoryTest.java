package com.nonpolynomial.btleplug.android.impl;

import java.util.Arrays;
import java.util.List;
import java.util.UUID;
import org.junit.Test;
import static org.junit.Assert.assertThrows;

public class ControlInventoryTest {
    @Test public void duplicateAnywhereBlocksControlAndPreservesMeasurements() {
        UUID feature = uuid("2acc"), telemetry = uuid("2ad2");
        for (String id : Arrays.asList("2ad9", "2ad6", "2ad5", "2acc", "2ad8", "2ada")) {
            UUID limit = uuid(id);
            List<UUID> inventory = Arrays.asList(telemetry, limit, limit);
            ControlInventory.check(telemetry, inventory, value -> value);
            assertThrows(IllegalStateException.class, () ->
                ControlInventory.check(feature, inventory, value -> value));
            ControlInventory.check(feature, Arrays.asList(telemetry, limit), value -> value);
        }
    }

    private static UUID uuid(String id) {
        return UUID.fromString("0000" + id + "-0000-1000-8000-00805f9b34fb");
    }
}
