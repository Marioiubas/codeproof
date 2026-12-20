package com.acme.text

import java.text.Normalizer

fun String.slugify(): String =
    Normalizer.normalize(this, Normalizer.Form.NFD)
        .replace(Regex("\\p{M}+"), "")
        .lowercase()
        .replace(Regex("[^a-z0-9]+"), "-")
        .trim('-')

fun String.transliterateCyrillic(): String = TODO()
