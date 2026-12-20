package com.example.flags;

import java.util.Map;
import java.util.Objects;

/** Feature switches read from configuration; a disabled flag hides the feature. */
public final class FeatureFlags {

    private final Map<String, Boolean> flags;

    public FeatureFlags(Map<String, Boolean> flags) {
        this.flags = Map.copyOf(Objects.requireNonNull(flags));
    }

    public boolean isDisabled(String name) {
        return !flags.getOrDefault(name, false);
    }

    /** Returns the flags to skip when rendering the admin page. */
    public Map<String, Boolean> skipped() {
        return flags.entrySet().stream()
                .filter(e -> !e.getValue())
                .collect(java.util.stream.Collectors.toMap(Map.Entry::getKey, Map.Entry::getValue));
    }
}
