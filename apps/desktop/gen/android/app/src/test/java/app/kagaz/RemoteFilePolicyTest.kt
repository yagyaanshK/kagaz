package app.kagaz

import org.junit.Assert.*
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files

class RemoteFilePolicyTest {
    @Test fun namesCannotTraverseFoldersOrHideControlCharacters() {
        for (name in listOf("", " ", ".", "..", "../other", "folder/file", "folder\\file", "line\nname", "nul\u0000name", "x".repeat(256))) {
            assertThrows(IllegalArgumentException::class.java) { RemoteFilePolicy.name(name) }
        }
        assertEquals("report 2026.pdf", RemoteFilePolicy.name("report 2026.pdf"))
        assertEquals("नमस्ते.txt", RemoteFilePolicy.name("नमस्ते.txt"))
    }
    @Test fun copiesWholeFilesAndEnforcesTheLimitBeforeWritingBeyondIt() {
        val bytes = ByteArray(150000) { (it * 31).toByte() }
        val output = ByteArrayOutputStream()
        assertEquals(bytes.size.toLong(), RemoteFilePolicy.copy(ByteArrayInputStream(bytes), output, bytes.size.toLong()))
        assertArrayEquals(bytes, output.toByteArray())
        val limited = ByteArrayOutputStream()
        assertThrows(IllegalArgumentException::class.java) { RemoteFilePolicy.copy(ByteArrayInputStream(bytes), limited, 70000) }
        assertTrue(limited.size() <= 70000)
        assertEquals(0L, RemoteFilePolicy.copy(ByteArrayInputStream(byteArrayOf()), ByteArrayOutputStream(), 0))
    }
    @Test fun cacheBoundaryDoesNotAcceptSiblingPrefixesOrEscapingLinks() {
        val root = Files.createTempDirectory("kagaz-files-test").toFile()
        try {
            val cache = File(root, "received").also { it.mkdir() }
            assertTrue(RemoteFilePolicy.inside(cache, File(cache, "batch/report.txt")))
            assertFalse(RemoteFilePolicy.inside(cache, File(root, "received-other/report.txt")))
            assertFalse(RemoteFilePolicy.inside(cache, File(cache, "../other")))
            Files.createSymbolicLink(File(cache, "escape").toPath(), root.toPath())
            assertFalse(RemoteFilePolicy.inside(cache, File(cache, "escape/private.txt")))
        } finally { root.deleteRecursively() }
    }
}
