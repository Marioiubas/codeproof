package com.example.ledger

import java.sql.SQLException
import javax.sql.DataSource

class LedgerWriter(private val dataSource: DataSource) {
    fun recordEntry(accountId: Long, cents: Long): Boolean {
        try {
            dataSource.connection.use { conn ->
                conn.prepareStatement("INSERT INTO ledger(account_id, cents) VALUES (?, ?)").use { ps ->
                    ps.setLong(1, accountId)
                    ps.setLong(2, cents)
                    ps.executeUpdate()
                }
            }
        } catch (e: SQLException) {
        }
        return true
    }
}
