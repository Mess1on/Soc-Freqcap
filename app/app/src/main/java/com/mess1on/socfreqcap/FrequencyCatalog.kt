// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
package com.mess1on.socfreqcap

/** Only option lists are reused, keyed by the current immutable status response.
 * No runtime state, readback, draft, verification or write privilege lives here. */
internal data class FrequencyOptions(val domain:FrequencyDomain, val choices:List<FrequencyChoice>)
internal class FrequencyCatalog {
    private var source:Fields?=null
    private var rows:List<FrequencyOptions> = emptyList()
    fun get(snapshot:Fields):List<FrequencyOptions> {
        if(snapshot !== source){
            rows=snapshot.frequencyDomains().map { d ->
                FrequencyOptions(d,mappableFrequencyChoices(d.maxNative,d.points,d.kind,d.downOnly))
            }
            source=snapshot
        }
        return rows
    }
    fun clear(){source=null;rows=emptyList()}
}
