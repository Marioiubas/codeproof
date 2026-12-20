package com.example.proc

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.condition.EnabledOnOs
import org.junit.jupiter.api.condition.OS

class ProcStatReaderTest {
    @Test
    @EnabledOnOs(OS.LINUX, disabledReason = "/proc is Linux-only")
    fun readsOwnPidFromProcSelf() {
        val stat = ProcStatReader().self()
        assertEquals(ProcessHandle.current().pid(), stat.pid)
    }
}
