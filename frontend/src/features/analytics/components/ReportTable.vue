<template>
  <div class="overflow-x-auto">
    <table class="block w-full text-right text-sm tabular-nums md:table md:min-w-[740px]">
      <thead class="sr-only text-xs text-muted-foreground md:not-sr-only">
        <tr>
          <th
            scope="col"
            class="pb-3 text-left font-normal"
          >
            {{ title }}
          </th>
          <th
            v-for="column in columns"
            :key="column.label"
            scope="col"
            class="pb-3 pl-2 font-normal"
          >
            {{ column.label }}
          </th>
        </tr>
      </thead>
      <tbody class="block md:table-row-group">
        <tr
          v-for="row in rows"
          :key="rowKey(row)"
          class="grid grid-cols-2 gap-x-2 gap-y-3 border-t py-4 first:border-t-0 hover:bg-muted/30 sm:grid-cols-3 md:table-row md:py-0 md:first:border-t"
        >
          <th
            scope="row"
            class="order-first min-w-0 self-center text-left font-medium break-all sm:col-span-2 md:max-w-48 md:py-3 md:pr-2"
          >
            <slot :row="row" />
          </th>
          <td
            v-for="column in columns"
            :key="column.label"
            class="min-w-0 text-right break-all md:pl-2"
            :class="[column.primary && 'order-first font-semibold md:font-medium', column.tone?.(row)]"
          >
            <span class="mb-0.5 block text-xs font-normal break-normal text-muted-foreground md:hidden">{{ column.label }}</span>
            {{ column.display(row) }}
          </td>
        </tr>
      </tbody>
    </table>
  </div>
</template>

<script setup lang="ts" generic="Row">
import type { ReportColumn } from '../utils/format'

defineProps<{
  title: string
  rows: Row[]
  columns: ReportColumn<Row>[]
  rowKey: (row: Row) => string
}>()
</script>
