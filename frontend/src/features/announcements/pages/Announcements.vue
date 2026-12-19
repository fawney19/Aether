<template>
  <div class="space-y-6 pb-8">
    <!-- 公告列表卡片 -->
    <Card
      variant="default"
      class="overflow-hidden"
    >
      <!-- 标题和操作栏 -->
      <div class="px-4 sm:px-6 py-3 sm:py-3.5 border-b border-border/60">
        <div class="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-3 sm:gap-4">
          <div class="shrink-0">
            <h3 class="text-sm sm:text-base font-semibold">
              {{ isAdmin ? t('nav.announcements') : (getI18nLocale() === 'zh-CN' ? '系统公告' : 'Announcements') }}
            </h3>
            <p class="text-xs text-muted-foreground mt-0.5">
              {{ isAdmin ? t('ui.manageSystemAnnouncementsAndNotifications') : t('ui.viewSystemAnnouncementsAndNotifications') }}
            </p>
          </div>
          <div class="flex flex-wrap items-center gap-2">
            <Badge
              v-if="unreadCount > 0"
              variant="default"
              class="px-3 py-1"
            >
              {{ unreadCount }} {{ t('ui.unread') }}
            </Badge>
            <div class="hidden sm:block h-4 w-px bg-border" />
            <Button
              v-if="isAdmin"
              variant="ghost"
              size="icon"
              class="h-8 w-8"
              :title="t('ui.newAnnouncement')"
              @click="openCreateDialog"
            >
              <Plus class="w-3.5 h-3.5" />
            </Button>
            <RefreshButton
              :loading="loading"
              @click="loadAnnouncements(currentPage)"
            />
          </div>
        </div>
      </div>

      <p
        v-if="activeOnly"
        class="px-4 py-2 text-sm"
        role="status"
      >
        {{ getI18nLocale() === 'zh-CN'
          ? '当前网关仅支持查看有效公告。更新网关后可管理已停用和定时公告。'
          : 'This gateway only lists active announcements. Update it to manage inactive and scheduled announcements.' }}
      </p>
      <!-- 内容区域 -->
      <div
        v-if="loading"
        class="flex items-center justify-center py-12"
      >
        <Loader2 class="w-8 h-8 animate-spin text-primary" />
      </div>

      <div
        v-else-if="loadError"
        role="alert"
        class="flex items-center gap-3 p-4"
      >
        <span>{{ t('ui.failedToLoadAnnouncements') }}</span>
        <Button
          variant="outline"
          size="sm"
          @click="loadAnnouncements(currentPage)"
        >
          {{ t('vscodex.connection.retry') }}
        </Button>
      </div>
      <div
        v-else-if="announcements.length === 0"
        class="flex flex-col items-center justify-center py-12 text-center"
      >
        <Bell class="h-12 w-12 text-muted-foreground mb-3" />
        <h3 class="text-sm font-medium text-foreground">
          {{ t('ui.noAnnouncements') }}
        </h3>
        <p class="text-xs text-muted-foreground mt-1">
          {{ t('ui.noAnnouncementsHaveBeenPublishedYet') }}
        </p>
      </div>

      <div
        v-else
        class="overflow-x-auto"
      >
        <Table class="hidden xl:table">
          <TableHeader>
            <TableRow class="border-b border-border/60 hover:bg-transparent">
              <TableHead class="w-[80px] h-12 font-semibold text-center">
                {{ t('ui.typeba40014') }}
              </TableHead>
              <TableHead class="h-12 font-semibold">
                {{ t('ui.summary') }}
              </TableHead>
              <TableHead class="w-[120px] h-12 font-semibold">
                {{ t('ui.publishedBy') }}
              </TableHead>
              <TableHead class="w-[140px] h-12 font-semibold">
                {{ t('ui.publishedAt') }}
              </TableHead>
              <TableHead class="w-[80px] h-12 font-semibold text-center">
                {{ t('ui.status6320b4a') }}
              </TableHead>
              <TableHead
                v-if="isAdmin"
                class="w-[80px] h-12 font-semibold text-center"
              >
                {{ t('ui.pin') }}
              </TableHead>
              <TableHead
                v-if="isAdmin"
                class="w-[80px] h-12 font-semibold text-center"
              >
                {{ t('ui.enablef4f0ead') }}
              </TableHead>
              <TableHead
                v-if="isAdmin"
                class="w-[100px] h-12 font-semibold text-center"
              >
                {{ t('ui.actionsed31fbb') }}
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="announcement in announcements"
              :key="announcement.id"
              :class="'border-b border-border/40 transition-colors cursor-pointer ' + (announcement.is_read ? 'hover:bg-muted/30' : 'bg-primary/5 hover:bg-primary/10')"
              @click="viewAnnouncementDetail(announcement)"
            >
              <TableCell class="py-4 text-center">
                <div class="flex flex-col items-center gap-1">
                  <component
                    :is="getAnnouncementIcon(announcement.type)"
                    class="w-5 h-5"
                    :class="getIconColor(announcement.type)"
                  />
                  <span
                    class="text-xs font-medium"
                    :class="[getTypeTextColor(announcement.type)]"
                  >
                    {{ getTypeLabel(announcement.type) }}
                  </span>
                </div>
              </TableCell>
              <TableCell class="py-4">
                <div class="flex-1 min-w-0">
                  <div class="flex items-center gap-2 mb-1">
                    <span
                      translate="no"
                      class="text-sm font-medium text-foreground"
                    >{{ announcement.title }}</span>
                    <Badge
                      v-if="announcement.requires_ack"
                      variant="outline"
                      class="text-[10px] px-1.5 py-0"
                    >
                      {{ popupReminderLabel }}
                    </Badge>
                    <Pin
                      v-if="announcement.is_pinned"
                      class="w-3.5 h-3.5 text-muted-foreground flex-shrink-0"
                    />
                  </div>
                  <p
                    translate="no"
                    class="text-xs text-muted-foreground line-clamp-1"
                  >
                    {{ getPlainText(announcement.content) }}
                  </p>
                </div>
              </TableCell>
              <TableCell class="py-4 text-sm text-muted-foreground">
                {{ announcement.author.username }}
              </TableCell>
              <TableCell class="py-4 text-xs text-muted-foreground">
                {{ formatTimeAgo(announcement.created_at) }}
              </TableCell>
              <TableCell class="py-4 text-center">
                <Badge
                  v-if="!isCurrentAnnouncement(announcement)"
                  variant="secondary"
                  class="text-xs px-2.5 py-0.5"
                >
                  {{ publicationState(announcement) }}
                </Badge>
                <Badge
                  v-else-if="announcement.is_read"
                  variant="secondary"
                  class="text-xs px-2.5 py-0.5"
                >
                  {{ t('ui.read') }}
                </Badge>
                <Badge
                  v-else
                  variant="default"
                  class="text-xs px-2.5 py-0.5"
                >
                  {{ t('ui.unread4d0680f') }}
                </Badge>
              </TableCell>
              <TableCell
                v-if="isAdmin"
                class="py-4"
                @click.stop
              >
                <div class="flex items-center justify-center">
                  <Switch
                    :model-value="announcement.is_pinned"
                    class="data-[state=checked]:bg-emerald-500"
                    @update:model-value="toggleAnnouncementPin(announcement, $event)"
                  />
                </div>
              </TableCell>
              <TableCell
                v-if="isAdmin"
                class="py-4"
                @click.stop
              >
                <div class="flex items-center justify-center">
                  <Switch
                    :model-value="announcement.is_active"
                    class="data-[state=checked]:bg-primary"
                    @update:model-value="toggleAnnouncementActive(announcement, $event)"
                  />
                </div>
              </TableCell>
              <TableCell
                v-if="isAdmin"
                class="py-4"
                @click.stop
              >
                <div class="flex items-center justify-center gap-1">
                  <Button
                    variant="ghost"
                    size="icon"
                    class="h-8 w-8"
                    :aria-label="t('ui.editAnnouncement')"
                    @click="openEditDialog(announcement)"
                  >
                    <SquarePen class="w-4 h-4" />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon"
                    class="h-9 w-9 hover:bg-rose-500/10 hover:text-rose-600"
                    :aria-label="t('ui.delete')"
                    @click="confirmDelete(announcement)"
                  >
                    <Trash2 class="w-4 h-4" />
                  </Button>
                </div>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>

        <!-- 移动端卡片列表 -->
        <div
          v-if="announcements.length > 0"
          class="xl:hidden divide-y divide-border/40"
        >
          <div
            v-for="announcement in announcements"
            :key="announcement.id"
            class="p-4 space-y-2 cursor-pointer transition-colors"
            :class="[
              announcement.is_read ? 'hover:bg-muted/30' : 'bg-primary/5 hover:bg-primary/10'
            ]"
            @click="viewAnnouncementDetail(announcement)"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="flex items-center gap-2">
                <component
                  :is="getAnnouncementIcon(announcement.type)"
                  class="w-4 h-4 shrink-0"
                  :class="getIconColor(announcement.type)"
                />
                <span
                  translate="no"
                  class="font-medium text-sm"
                >{{ announcement.title }}</span>
                <Badge
                  v-if="announcement.requires_ack"
                  variant="outline"
                  class="text-[10px] shrink-0"
                >
                  {{ popupReminderLabel }}
                </Badge>
                <Pin
                  v-if="announcement.is_pinned"
                  class="w-3.5 h-3.5 text-muted-foreground shrink-0"
                />
              </div>
              <Badge
                :variant="announcement.is_read || !isCurrentAnnouncement(announcement) ? 'secondary' : 'default'"
                class="text-xs shrink-0"
              >
                {{ isCurrentAnnouncement(announcement) ? (announcement.is_read ? t('ui.read') : t('ui.unread4d0680f')) : publicationState(announcement) }}
              </Badge>
            </div>
            <p
              translate="no"
              class="text-xs text-muted-foreground line-clamp-2"
            >
              {{ getPlainText(announcement.content) }}
            </p>
            <div class="flex items-center gap-2 text-xs text-muted-foreground">
              <span>{{ announcement.author.username }}</span>
              <span>·</span>
              <span>{{ formatTimeAgo(announcement.created_at) }}</span>
            </div>
            <div
              v-if="isAdmin"
              class="flex items-center gap-4 pt-2"
              @click.stop
            >
              <div class="flex items-center gap-2">
                <span class="text-xs text-muted-foreground">{{ t('ui.pin') }}</span>
                <Switch
                  :model-value="announcement.is_pinned"
                  class="data-[state=checked]:bg-emerald-500 scale-75"
                  @update:model-value="toggleAnnouncementPin(announcement, $event)"
                />
              </div>
              <div class="flex items-center gap-2">
                <span class="text-xs text-muted-foreground">{{ t('ui.enablef4f0ead') }}</span>
                <Switch
                  :model-value="announcement.is_active"
                  class="data-[state=checked]:bg-primary scale-75"
                  @update:model-value="toggleAnnouncementActive(announcement, $event)"
                />
              </div>
              <div class="flex items-center gap-1 ml-auto">
                <Button
                  variant="ghost"
                  size="icon"
                  class="h-7 w-7"
                  :aria-label="t('ui.editAnnouncement')"
                  @click="openEditDialog(announcement)"
                >
                  <SquarePen class="w-3.5 h-3.5" />
                </Button>
                <Button
                  variant="ghost"
                  size="icon"
                  class="h-7 w-7 hover:text-destructive"
                  :aria-label="t('ui.delete')"
                  @click="confirmDelete(announcement)"
                >
                  <Trash2 class="w-3.5 h-3.5" />
                </Button>
              </div>
            </div>
          </div>
        </div>
      </div>

      <!-- 分页 -->
      <Pagination
        v-if="!loading && total > 0"
        :current="currentPage"
        :total="total"
        :page-size="pageSize"
        cache-key="announcements-page-size"
        @update:current="loadAnnouncements($event)"
        @update:page-size="pageSize = $event; loadAnnouncements(1)"
      />
    </Card>

    <!-- 创建/编辑公告对话框 -->
    <Dialog
      v-model="dialogOpen"
      size="xl"
    >
      <template #header>
        <div class="border-b border-border px-6 py-4">
          <div class="flex items-center gap-3">
            <div class="flex h-9 w-9 items-center justify-center rounded-lg bg-primary/10 flex-shrink-0">
              <Bell class="h-5 w-5 text-primary" />
            </div>
            <div class="flex-1 min-w-0">
              <h3 class="text-lg font-semibold text-foreground leading-tight">
                {{ editingAnnouncement ? t('ui.editAnnouncement') : t('ui.newAnnouncement') }}
              </h3>
              <p class="text-xs text-muted-foreground">
                {{ editingAnnouncement ? t('ui.editAnnouncementContentAndSettings') : t('ui.publishANewSystemAnnouncement') }}
              </p>
            </div>
          </div>
        </div>
      </template>

      <form
        class="space-y-4"
        @submit.prevent="saveAnnouncement"
      >
        <div class="space-y-2">
          <Label
            for="title"
            class="text-sm font-medium"
          >{{ t('ui.title') }}</Label>
          <Input
            id="title"
            v-model="formData.title"
            :placeholder="t('ui.enterAnnouncementTitle')"
            class="h-11"
            required
          />
        </div>

        <div class="space-y-2">
          <Label
            for="content"
            class="text-sm font-medium"
          >{{ t('ui.contentMarkdownSupported') }}</Label>
          <Textarea
            id="content"
            v-model="formData.content"
            :placeholder="t('ui.enterAnnouncementContentInMarkdown')"
            rows="10"
            required
          />
        </div>

        <div class="grid grid-cols-2 gap-4">
          <div class="space-y-2">
            <Label
              for="type"
              class="text-sm font-medium"
            >{{ t('ui.typeba40014') }}</Label>
            <Select
              v-model="formData.type"
            >
              <SelectTrigger
                id="type"
                class="h-11"
              >
                <SelectValue :placeholder="t('ui.selectType')" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="info">
                  {{ t('ui.information') }}
                </SelectItem>
                <SelectItem value="warning">
                  {{ t('ui.warning') }}
                </SelectItem>
                <SelectItem value="maintenance">
                  {{ t('ui.maintenance') }}
                </SelectItem>
                <SelectItem value="important">
                  {{ t('ui.important') }}
                </SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div class="space-y-2">
            <Label
              for="priority"
              class="text-sm font-medium"
            >{{ t('ui.priority565d646') }}</Label>
            <Input
              id="priority"
              v-model.number="formData.priority"
              type="number"
              placeholder="0"
              class="h-11"
              min="0"
              max="10"
            />
          </div>
        </div>

        <div class="flex flex-wrap items-center gap-x-6 gap-y-3 p-3 border rounded-lg bg-muted/50">
          <div class="flex items-center gap-2">
            <input
              id="pinned"
              v-model="formData.is_pinned"
              type="checkbox"
              class="h-4 w-4 rounded border-gray-300 cursor-pointer"
            >
            <Label
              for="pinned"
              class="cursor-pointer text-sm"
            >{{ t('ui.pinAnnouncement') }}</Label>
          </div>
          <div class="flex items-center gap-2">
            <input
              id="requires-ack"
              v-model="formData.requires_ack"
              type="checkbox"
              class="h-4 w-4 rounded border-gray-300 cursor-pointer"
            >
            <Label
              for="requires-ack"
              class="cursor-pointer text-sm"
            >{{ popupReminderLabel }}</Label>
          </div>
          <div
            v-if="editingAnnouncement"
            class="flex items-center gap-2"
          >
            <input
              id="active"
              v-model="formData.is_active"
              type="checkbox"
              class="h-4 w-4 rounded border-gray-300 cursor-pointer"
            >
            <Label
              for="active"
              class="cursor-pointer text-sm"
            >{{ t('ui.enablef4f0ead') }}</Label>
          </div>
        </div>
      </form>

      <template #footer>
        <Button
          :disabled="saving"
          class="h-10 px-5"
          @click="saveAnnouncement"
        >
          <Loader2
            v-if="saving"
            class="animate-spin h-4 w-4 mr-2"
          />
          {{ editingAnnouncement ? t('ui.save') : t('ui.create') }}
        </Button>
        <Button
          variant="outline"
          type="button"
          class="h-10 px-5"
          @click="dialogOpen = false"
        >
          {{ t('common.cancel') }}
        </Button>
      </template>
    </Dialog>

    <!-- 删除确认对话框 -->
    <AlertDialog
      v-model="deleteDialogOpen"
      type="danger"
      :title="t('ui.confirmDeletion')"
      :description="t('ui.deleteAnnouncementValueThisCannotBeUndone', { value: deletingAnnouncement?.title ?? '' })"
      :confirm-text="t('ui.delete')"
      :loading="deleting"
      @confirm="deleteAnnouncement"
      @cancel="deleteDialogOpen = false"
    />

    <!-- 公告详情对话框 -->
    <AnnouncementDialog
      v-model="detailDialogOpen"
      :announcement="viewingAnnouncement"
    />
  </div>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'
const { t } = useI18n()

import { getI18nLocale } from '@/i18n'
import { formatTimeAgo } from '@/utils/format'
import { ref, onMounted, computed, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { announcementApi, type Announcement } from '@/api/announcements'
import { useAuthStore } from '@/stores/auth'
import { useAnnouncementStore } from '@/stores/announcements'
import {
  Card,
  Button,
  Badge,
  Input,
  Label,
  Textarea,
  Dialog,
  Pagination,
  RefreshButton,
  Table,
  TableHeader,
  TableBody,
  TableRow,
  TableHead,
  TableCell,
  Switch
} from '@/components/ui'
import Select from '@/components/ui/select.vue'
import SelectTrigger from '@/components/ui/select-trigger.vue'
import SelectValue from '@/components/ui/select-value.vue'
import SelectContent from '@/components/ui/select-content.vue'
import SelectItem from '@/components/ui/select-item.vue'
import { AlertDialog } from '@/components/common'
import AnnouncementDialog from '@/components/common/AnnouncementDialog.vue'
import { Bell, AlertCircle, AlertTriangle, Info, Pin, Wrench, Loader2, Plus, SquarePen, Trash2 } from 'lucide-vue-next'
import { useToast } from '@/composables/useToast'
import { log } from '@/utils/logger'

const { success, error: showError } = useToast()
const authStore = useAuthStore()
const announcementStore = useAnnouncementStore()
const route = useRoute()
const router = useRouter()
const isAdmin = computed(() => authStore.isAdmin && route.name === 'AnnouncementManagement')
const popupReminderLabel = computed(() => getI18nLocale() === 'zh-CN' ? '弹窗提醒' : 'Popup reminder')

const announcements = ref<Announcement[]>([])
const loading = ref(false)
const loadError = ref(false)
const activeOnly = ref(false)
let loadId = 0
const total = ref(0)
const pageUnreadCount = ref(0)
const unreadCount = computed(() => announcementStore.unreadCount ?? pageUnreadCount.value)
const currentPage = ref(1)
const pageSize = ref(20)

// 对话框状态
const dialogOpen = ref(false)
const deleteDialogOpen = ref(false)
const detailDialogOpen = ref(false)
const editingAnnouncement = ref<Announcement | null>(null)
const deletingAnnouncement = ref<Announcement | null>(null)
const viewingAnnouncement = ref<Announcement | null>(null)
const saving = ref(false)
const deleting = ref(false)

// 表单数据
const formData = ref({
  title: '',
  content: '',
  type: 'info' as 'info' | 'warning' | 'maintenance' | 'important',
  priority: 0,
  is_pinned: false,
  is_active: true,
  requires_ack: false
})

onMounted(() => {
  loadAnnouncements()
})

watch(() => route.query.create, value => {
  if (value !== '1') return
  if (isAdmin.value) openCreateDialog()
  const query = { ...route.query }
  delete query.create
  void router.replace({ query })
}, { immediate: true })

watch([() => announcementStore.items, () => announcementStore.unreadCount], ([items, count]) => {
  const readStates = new Map(items.map(item => [item.id, item.is_read]))
  for (const announcement of announcements.value) {
    if (count === 0 && isCurrentAnnouncement(announcement)) announcement.is_read = true
    else if (readStates.has(announcement.id)) announcement.is_read = readStates.get(announcement.id)
  }
})

async function loadAnnouncements(page = 1) {
  const request = ++loadId
  loading.value = true
  loadError.value = false
  activeOnly.value = false
  currentPage.value = page
  try {
    const params = {
      limit: pageSize.value,
      offset: (page - 1) * pageSize.value
    }
    const response = isAdmin.value
      ? await announcementApi.getManagementAnnouncements(params).catch(err => {
          if (err?.response?.status !== 404) throw err
          if (request === loadId) activeOnly.value = true
          return announcementApi.getUserAnnouncements(params)
        })
      : await announcementApi.getUserAnnouncements(params)
    if (request !== loadId) return
    if (!response.items.length && page > 1 && response.total <= params.offset) {
      return await loadAnnouncements(Math.max(1, Math.ceil(response.total / pageSize.value)))
    }
    announcements.value = response.items
    total.value = response.total
    pageUnreadCount.value = response.unread_count || 0
  } catch (error) {
    if (request !== loadId) return
    log.error('加载公告失败:', error)
    loadError.value = true
  } finally {
    if (request === loadId) loading.value = false
  }
}

function publicationState(announcement: Announcement) {
  const zh = getI18nLocale() === 'zh-CN'
  if (!announcement.is_active) return zh ? '已停用' : 'Disabled'
  if (announcement.start_time && Date.parse(announcement.start_time) > Date.now()) return zh ? '待发布' : 'Scheduled'
  return zh ? '已过期' : 'Expired'
}

function isCurrentAnnouncement(announcement: Announcement) {
  const now = Date.now()
  return announcement.is_active
    && (!announcement.start_time || Date.parse(announcement.start_time) <= now)
    && (!announcement.end_time || Date.parse(announcement.end_time) >= now)
}

async function viewAnnouncementDetail(announcement: Announcement) {
  viewingAnnouncement.value = announcement
  detailDialogOpen.value = true
  if (!announcement.is_read && isCurrentAnnouncement(announcement)) {
    try {
      await announcementStore.markRead(announcement.id)
      if (!announcement.is_read) {
        announcement.is_read = true
        pageUnreadCount.value = Math.max(0, pageUnreadCount.value - 1)
      }
    } catch (error) {
      log.error('标记已读失败:', error)
    }
  }
}

function openCreateDialog() {
  editingAnnouncement.value = null
  formData.value = {
    title: '',
    content: '',
    type: 'info',
    priority: 0,
    is_pinned: false,
    is_active: true,
    requires_ack: false
  }
  dialogOpen.value = true
}

function openEditDialog(announcement: Announcement) {
  editingAnnouncement.value = announcement
  formData.value = {
    title: announcement.title,
    content: announcement.content,
    type: announcement.type,
    priority: announcement.priority,
    is_pinned: announcement.is_pinned,
    is_active: announcement.is_active,
    requires_ack: !!announcement.requires_ack
  }
  dialogOpen.value = true
}

async function toggleAnnouncementPin(announcement: Announcement, newStatus: boolean) {
  try {
    await announcementApi.updateAnnouncement(announcement.id, {
      is_pinned: newStatus
    })
    announcement.is_pinned = newStatus
    success(newStatus ? t('ui.pinned') : t('ui.unpinned'))
    void announcementStore.refresh()
  } catch (error) {
    log.error('更新置顶状态失败:', error)
    showError(t('ui.failedToUpdatePinStatus'))
  }
}

async function toggleAnnouncementActive(announcement: Announcement, newStatus: boolean) {
  try {
    await announcementApi.updateAnnouncement(announcement.id, {
      is_active: newStatus
    })
    announcement.is_active = newStatus
    if (activeOnly.value) void loadAnnouncements(currentPage.value)
    success(newStatus ? t('ui.enableddfb8022') : t('ui.disabledbc5a87a'))
    void announcementStore.refresh()
  } catch (error) {
    log.error('更新启用状态失败:', error)
    showError(t('ui.failedToUpdateEnabledStatus'))
  }
}

async function saveAnnouncement() {
  if (!formData.value.title || !formData.value.content) {
    showError(t('ui.enterATitleAndContent'))
    return
  }

  saving.value = true
  try {
    if (editingAnnouncement.value) {
      // 更新
      await announcementApi.updateAnnouncement(editingAnnouncement.value.id, formData.value)
      success(t('ui.announcementUpdated'))
    } else {
      // 创建
      await announcementApi.createAnnouncement(formData.value)
      success(t('ui.announcementCreated'))
    }
    dialogOpen.value = false
    void announcementStore.refresh()
    loadAnnouncements(currentPage.value)
  } catch (error) {
    log.error('保存失败:', error)
    showError(t('ui.failedToSave'))
  } finally {
    saving.value = false
  }
}

function confirmDelete(announcement: Announcement) {
  deletingAnnouncement.value = announcement
  deleteDialogOpen.value = true
}

async function deleteAnnouncement() {
  if (!deletingAnnouncement.value) return

  deleting.value = true
  try {
    await announcementApi.deleteAnnouncement(deletingAnnouncement.value.id)
    success(t('ui.announcementDeleted'))
    deleteDialogOpen.value = false
    void announcementStore.refresh()
    loadAnnouncements(currentPage.value)
  } catch (error) {
    log.error('删除失败:', error)
    showError(t('ui.deletionFailed'))
  } finally {
    deleting.value = false
  }
}

function getAnnouncementIcon(type: string) {
  switch (type) {
    case 'important':
      return AlertCircle
    case 'warning':
      return AlertTriangle
    case 'maintenance':
      return Wrench
    default:
      return Info
  }
}

function getIconColor(type: string) {
  switch (type) {
    case 'important':
      return 'text-red-500'
    case 'warning':
      return 'text-yellow-500'
    case 'maintenance':
      return 'text-orange-500'
    default:
      return 'text-primary'
  }
}

function getTypeTextColor(type: string): string {
  switch (type) {
    case 'important':
      return 'text-red-600 dark:text-red-400'
    case 'warning':
      return 'text-yellow-600 dark:text-yellow-400'
    case 'maintenance':
      return 'text-orange-600 dark:text-orange-400'
    default:
      return 'text-primary'
  }
}

function getTypeLabel(type: string): string {
  switch (type) {
    case 'important':
      return t('ui.important')
    case 'warning':
      return t('ui.warning')
    case 'maintenance':
      return t('ui.maintenance')
    default:
      return t('ui.information')
  }
}

function getPlainText(content: string): string {
  // 简单地移除 Markdown 标记，用于预览
  return content
    .replace(/[#*_`~[\]()]/g, '')
    .replace(/\n+/g, ' ')
    .trim()
    .substring(0, 200)
}

</script>

<style scoped>
/* Markdown 内容样式 */
:deep(.prose) {
  max-width: none;
}

:deep(.prose p) {
  margin-top: 0.5em;
  margin-bottom: 0.5em;
}

:deep(.prose ul) {
  margin-top: 0.5em;
  margin-bottom: 0.5em;
}

:deep(.prose li) {
  margin-top: 0.25em;
  margin-bottom: 0.25em;
}

:deep(.prose h1),
:deep(.prose h2),
:deep(.prose h3) {
  margin-top: 1em;
  margin-bottom: 0.5em;
}

:deep(.prose code) {
  @apply bg-gray-100 dark:bg-muted px-1 py-0.5 rounded text-sm;
}

:deep(.prose pre) {
  @apply bg-gray-100 dark:bg-card p-3 rounded-lg overflow-x-auto;
}

.line-clamp-2 {
  display: -webkit-box;
  -webkit-line-clamp: 2;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
</style>
