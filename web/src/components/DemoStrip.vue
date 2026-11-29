<script setup lang="ts">
import { useHass } from '@/stores/hass'
import { demoSite } from '@/utils/demoSite'

// The demo house is a pretend server in this browser. On the demo site the way on is to get
// Runewatt; in a development build, back to the sign-in page.
const hass = useHass()
</script>

<template>
  <div v-if="hass.mode === 'demo'" class="strip" role="note" data-testid="demo-strip">
    <span><strong>Demo house.</strong> Nothing here is real, and nothing you change leaves this browser.</span>
    <a v-if="demoSite" class="go" href="https://github.com/Runewatt/Runewatt#readme">Get Runewatt</a>
    <button v-else type="button" class="go" data-testid="leave-demo" @click="hass.logout()">Leave the demo</button>
  </div>
</template>

<style scoped>
.strip {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px 16px;
  margin-bottom: 20px;
  padding: 10px 16px;
  border-radius: var(--radius-m);
  background: var(--fill);
  color: var(--ink);
  font-size: var(--t-s);
}
.go {
  flex: none;
  font: inherit;
  font-weight: 700;
  color: var(--accent);
  background: none;
  border: 0;
  padding: 0;
  cursor: pointer;
  text-decoration: none;
}
.go:hover {
  text-decoration: underline;
}
</style>
