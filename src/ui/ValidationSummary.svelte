<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import type { SettingsValidation } from '../personal'
  let { report }: { report: SettingsValidation } = $props()
  const labels = { valid: 'Valid', invalid: 'Invalid', blocked: 'Blocked', cannotValidate: 'Cannot validate' }
  const fields: Record<string,string> = {
    memoryMib: 'Memory (MiB)', javaSource: 'Java source', javaHome: 'Java home',
    javaVersion: 'Java version', javaArchitecture: 'Java architecture', managedJava: 'Managed Java'
  }
  let java = $derived(report.effective?.java)
  let observed = $derived([java?.version, java?.major ? 'Java ' + java.major : null, java?.architecture].filter(Boolean).join(' · '))
</script>
<section aria-label="Settings validation">
  <h4>Validation · {labels[report.state]}</h4>
  <p>{report.message}</p>
  {#if java}
    <p>Java {java.requiredMajor} required from {java.source}. Effective Java {observed || 'unresolved'}. Managed Java {java.managedState}.</p>
  {/if}
  {#if report.issues.length}
    <ul>
      {#each report.issues as issue}
        <li>
          <strong>{fields[issue.field] ?? issue.field.replace(/([A-Z])/g, ' $1')} · {issue.severity}</strong>
          <p>{issue.reason}</p>
          <p>{#if issue.selected && issue.selected !== 'Unavailable'}Selected {issue.selected}. {/if}Expected {issue.effective}.</p>
          <p>{issue.remediation}</p>
        </li>
      {/each}
    </ul>
  {/if}
</section>
<style>
  section { margin-block: 1rem; overflow-wrap: anywhere }
  p { margin: .25rem 0; font-size: .875rem }
  strong { text-transform: capitalize }
  li { margin-top: .75rem }
</style>
