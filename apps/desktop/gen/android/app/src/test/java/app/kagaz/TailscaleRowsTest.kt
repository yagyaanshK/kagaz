package app.kagaz

import org.junit.Assert.*
import org.junit.Test

class TailscaleRowsTest {
    @Test fun readsMergedAndSeparateComposeRows() {
        val expected = TailscaleDevice("study-pc", "100.64.0.9")
        assertEquals(expected, TailscaleRows.parse(listOf("study-pc\n100.64.0.9")))
        assertEquals(expected, TailscaleRows.parse(listOf("study-pc", "100.64.0.9")))
        assertEquals(expected, TailscaleRows.parse(listOf("study-pc", "study-pc", "100.64.0.9")))
        assertEquals(TailscaleDevice("tablet", "fd7a:115c:a1e0::9"), TailscaleRows.parse(listOf("tablet", "fd7a:115c:a1e0::9")))
    }
    @Test fun rejectsUnrelatedScreensAndMalformedAddresses() {
        for (text in listOf(
            listOf("Account", "person@example.com", "100.64.0.9"),
            listOf("one", "100.64.0.9", "two", "100.64.0.10"),
            listOf("study-pc", "192.0.2.9"), listOf("study-pc", "100.64.0.999"),
            listOf("study-pc", "100.63.0.9"), listOf("study-pc", "100.128.0.9"),
            listOf("study-pc", "100.100.100.100"), listOf("study-pc", "fd7a:115c:a1e0:invalid"),
            listOf("study-pc", "study-pc.example.ts.net"), listOf("Sign in"))) {
            assertNull(TailscaleRows.parse(text))
        }
    }
    @Test fun overlappingScrollPagesAreDeduplicatedAndAddressChangesFail() {
        val all = TailscaleCollection()
        val one = TailscaleDevice("one", "100.64.0.9")
        val two = TailscaleDevice("two", "100.64.0.10")
        all.add(listOf(one)); all.add(listOf(one, two))
        assertEquals(listOf(one, two), all.result())
        assertThrows(IllegalArgumentException::class.java) { all.add(listOf(one.copy(name = "other-account"))) }
    }
    @Test fun capsCollectionSize() {
        val all = TailscaleCollection(1)
        all.add(listOf(TailscaleDevice("one", "100.64.0.9")))
        assertThrows(IllegalArgumentException::class.java) { all.add(listOf(TailscaleDevice("one", "100.64.0.9"), TailscaleDevice("two", "100.64.0.10"))) }
    }
    @Test fun aScrollThatSkipsAPageCannotReportACompleteList() {
        val all = TailscaleCollection()
        all.add((1..6).map { TailscaleDevice("lab-$it", "100.64.0.$it") })
        val error = assertThrows(IllegalArgumentException::class.java) {
            all.add((11..18).map { TailscaleDevice("lab-$it", "100.64.0.$it") })
        }
        assertTrue(error.message!!.contains("skipped rows"))
    }
    @Test fun aStickyHeaderDeviceCannotHideSkippedRows() {
        val all = TailscaleCollection()
        val own = TailscaleDevice("this-phone", "100.64.0.100")
        all.add(listOf(own) + (1..6).map { TailscaleDevice("lab-$it", "100.64.0.$it") })
        assertThrows(IllegalArgumentException::class.java) {
            all.add(listOf(own) + (11..18).map { TailscaleDevice("lab-$it", "100.64.0.$it") })
        }
    }
}
