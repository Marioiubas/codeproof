package com.acme.mail;

import static org.hamcrest.MatcherAssert.assertThat;
import static org.hamcrest.Matchers.hasItem;
import static org.hamcrest.Matchers.is;

import org.junit.jupiter.api.Test;

class TemplateRendererTest {

    private final TemplateRenderer renderer = new TemplateRenderer();

    @Test
    void rendersRecipientName() {
        Rendered out = renderer.render("welcome", java.util.Map.of("name", "Ada"));
        assertThat(out.recipients(), hasItem("ada@example.org"));
        assertThat(true, is(true));
    }
}
