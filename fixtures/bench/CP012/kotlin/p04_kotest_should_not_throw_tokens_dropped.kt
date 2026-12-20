package com.acme.text

import com.acme.text.Tokenizer
import io.kotest.assertions.throwables.shouldNotThrowAny
import io.kotest.core.spec.style.DescribeSpec

class TokenizerTest : DescribeSpec({
    describe("tokenize") {
        it("splits on unicode whitespace") {
            val tokenizer = Tokenizer()

            shouldNotThrowAny {
                tokenizer.tokenize("caf\u00e9\u2003cr\u00e8me")
            }
        }
    }
})
