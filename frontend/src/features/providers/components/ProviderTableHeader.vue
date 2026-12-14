<template>
  <div class="provider-header grid min-h-[65px] items-center gap-x-3 border-b border-border px-4 sm:px-5">
    <div class="flex min-h-16 min-w-0 items-center gap-2">
      <h3 class="min-w-0 text-sm font-semibold text-foreground sm:text-base">
        {{ t('ui.providerManagement') }}
      </h3>
      <span
        v-if="total !== undefined && !loading"
        class="hidden rounded-full bg-muted px-2 py-0.5 text-xs font-medium tabular-nums text-foreground min-[360px]:inline"
      >{{ total }}</span>
    </div>

    <div
      v-if="hasProviders || hasActiveFilters"
      class="provider-filters flex min-w-0 items-center gap-2"
    >
      <!-- 搜索框 -->
      <div class="relative min-w-0 flex-1">
        <Search class="absolute left-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted-foreground/70 z-10 pointer-events-none" />
        <Input
          id="provider-search"
          :model-value="searchQuery"
          type="search"
          :aria-label="t('ui.searchProviders')"
          :placeholder="t('ui.searchProviders')"
          class="h-9 w-full rounded-lg bg-background pl-8 pr-2 text-sm"
          @update:model-value="$emit('update:searchQuery', $event)"
        />
      </div>

      <!-- API 格式筛选 -->
      <div class="provider-format-filter">
        <Select
          :model-value="filterApiFormat"
          @update:model-value="$emit('update:filterApiFormat', $event)"
        >
          <SelectTrigger
            class="h-9 w-28 rounded-lg bg-background px-2.5 text-xs shadow-none"
            :aria-label="t('ui.filterApiFormat')"
          >
            <SelectValue :placeholder="t('ui.allFormats')" />
          </SelectTrigger>
          <SelectContent>
            <SelectItem
              v-for="fmt in apiFormatFilters"
              :key="fmt.value"
              :value="fmt.value"
            >
              {{ fmt.label }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>

      <!-- 模型筛选 -->
      <div
        v-if="showModelFilter !== false"
        class="provider-format-filter"
      >
        <Select
          :model-value="filterModel"
          @update:model-value="$emit('update:filterModel', $event)"
        >
          <SelectTrigger class="h-9 w-28 rounded-lg px-2.5 text-xs shadow-none">
            <SelectValue :placeholder="t('ui.allModels')" />
          </SelectTrigger>
          <SelectContent>
            <SelectItem
              v-for="model in modelFilters"
              :key="model.value"
              :value="model.value"
            >
              {{ model.label }}
            </SelectItem>
          </SelectContent>
        </Select>
      </div>

      <!-- 重置筛选 -->
      <Button
        v-if="hasActiveFilters"
        variant="ghost"
        size="icon"
        class="h-8 w-8 rounded-lg"
        :title="t('ui.resetFilters')"
        @click="$emit('resetFilters')"
      >
        <FilterX class="w-3.5 h-3.5" />
      </Button>
    </div>

    <div class="provider-actions -mr-1 flex items-center gap-1 text-foreground">
      <Button
        v-if="hasProviders"
        variant="ghost"
        size="icon"
        class="h-8 w-8 rounded-lg"
        :title="t('ui.batchProcessProviders')"
        :disabled="loading || total === 0"
        @click="$emit('batchProcess')"
      >
        <Users class="h-4 w-4" />
      </Button>
      <RefreshButton
        :loading="loading"
        @click="$emit('refresh')"
      />
      <Button
        v-if="hasProviders"
        size="icon"
        class="ml-1 h-8 w-8 rounded-lg"
        :title="t('ui.addProvider')"
        @click="$emit('addProvider')"
      >
        <Plus class="h-4 w-4" />
      </Button>
    </div>
  </div>
</template>

<script setup lang="ts">
import { Search, Plus, FilterX, Users } from 'lucide-vue-next'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Select from '@/components/ui/select.vue'
import SelectTrigger from '@/components/ui/select-trigger.vue'
import SelectValue from '@/components/ui/select-value.vue'
import SelectContent from '@/components/ui/select-content.vue'
import SelectItem from '@/components/ui/select-item.vue'
import RefreshButton from '@/components/ui/refresh-button.vue'
import type { FilterOption } from '@/features/providers/composables/useProviderFilters'
import { useI18n } from '@/i18n'

withDefaults(defineProps<{
  hasProviders?: boolean
  total?: number
  searchQuery: string
  filterApiFormat: string
  showModelFilter?: boolean
  filterModel: string
  apiFormatFilters: FilterOption[]
  modelFilters: FilterOption[]
  hasActiveFilters: boolean
  loading: boolean
}>(), { showModelFilter: true, hasProviders: true, total: undefined })

defineEmits<{
  'update:searchQuery': [value: string]
  'update:filterApiFormat': [value: string]
  'update:filterModel': [value: string]
  'resetFilters': []
  'batchProcess': []
  'addProvider': []
  'refresh': []
}>()

const { t } = useI18n()

</script>

<style scoped>
.provider-header {
  grid-template-columns: minmax(0, 1fr) auto;
}

.provider-filters {
  grid-area: 2 / 1 / auto / -1;
  padding-bottom: 1rem;
}

@container provider-directory (min-width: 40rem) {
  .provider-header {
    grid-template-columns: minmax(0, 1fr) auto auto;
  }

  .provider-filters {
    grid-area: auto;
    width: clamp(17rem, 46cqi, 22rem);
    padding-bottom: 0;
  }

  .provider-actions {
    grid-column: -2;
  }
}

@container provider-directory (min-width: 40rem) and (max-width: 48rem) {
  .provider-filters:lang(en) {
    width: 15rem;
  }
}

@container provider-directory (min-width: 64rem) {
  .provider-format-filter {
    display: none;
  }
}
</style>
