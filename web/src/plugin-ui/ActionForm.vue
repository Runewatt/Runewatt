<script setup lang="ts">
import { reactive, ref } from 'vue'
import type { PluginUi } from '../../../sdk/ui'
import type { UiComponent } from './types'
import { replySummary } from './validation'
import { t } from '@/i18n'
import { vBusy } from '@/composables/busy'
const props=defineProps<{definition:Extract<UiComponent,{type:'form'}>;api:PluginUi}>()
const values=reactive<Record<string,unknown>>(Object.create(null)), busy=ref(false), message=ref('')
async function submit(){
 if(busy.value || !confirm(t('pu.confirm',{label:props.definition.label,service:props.definition.service})))return
 busy.value=true;message.value=''
 try{const data:Record<string,unknown>=Object.create(null);for(const f of props.definition.fields){const value=values[f.name];data[f.name]=f.kind==='boolean'?!!value:f.kind==='number'?Number(value):String(value??'').slice(0,1024);if(f.kind==='number'&&!Number.isFinite(data[f.name]))throw new Error(t('pu.bad_number'))};message.value=replySummary(await props.api.call(props.definition.service,data))||t('pu.done')}catch(e){message.value=e instanceof Error?e.message:String(e)}finally{busy.value=false}
}
</script>
<template><form class="action-form" @submit.prevent="submit"><h2>{{definition.label}}</h2><label v-for="field in definition.fields" :key="field.name">{{field.label}}<input v-if="field.kind==='boolean'" v-model="values[field.name]" type="checkbox" :disabled="busy"/><input v-else v-model="values[field.name]" class="input" :type="field.kind==='number'?'number':'text'" maxlength="1024" :disabled="busy" autocomplete="off" /></label><button class="btn" v-busy="busy">{{definition.label}}</button><p role="status">{{message}}</p></form></template>
<style scoped>.action-form{display:grid;gap:12px;padding:20px;max-width:640px}.action-form label{display:grid;gap:6px}</style>
