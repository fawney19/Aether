<template>
  <PageContainer>
    <PageHeader
      :title="t('guide.nav.modules.emailConfig')"
      :description="t('ui.configureOutgoingEmailAndRegistrationEmailRestrictions')"
    />

    <div class="mt-6 space-y-6">
      <!-- SMTP 邮件配置 -->
      <CardSection
        :title="t('ui.smtpEmailConfiguration')"
        :description="t('ui.configureSmtpServiceForVerificationCodeEmails')"
      >
        <template #actions>
          <div
            v-if="canEdit"
            class="flex gap-2"
          >
            <Button
              size="sm"
              variant="outline"
              :disabled="!configReady || smtpSaveLoading || testSmtpLoading || clearPassword"
              @click="handleTestSmtp"
            >
              {{ testSmtpLoading ? t('ui.testing7b6187c') : t('ui.testConnection') }}
            </Button>
            <Button
              size="sm"
              :disabled="!configReady || smtpSaveLoading || testSmtpLoading"
              @click="saveSmtpConfig"
            >
              {{ smtpSaveLoading ? t('ui.saving') : t('ui.save') }}
            </Button>
          </div>
        </template>
        <fieldset
          :key="auth.user?.id"
          class="grid grid-cols-1 md:grid-cols-2 gap-6"
          :disabled="!canEdit || !configReady || smtpSaveLoading"
        >
          <div>
            <Label
              for="smtp-host"
              class="block text-sm font-medium"
            > {{ t('ui.smtpServerAddress') }} </Label>
            <Input
              id="smtp-host"
              v-model="emailConfig.smtp_host"
              type="text"
              placeholder="smtp.gmail.com"
              class="mt-1"
            />
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.mailServerAddress') }}
            </p>
          </div>

          <div>
            <Label
              for="smtp-port"
              class="block text-sm font-medium"
            > {{ t('ui.smtpPort') }} </Label>
            <Input
              id="smtp-port"
              v-model.number="emailConfig.smtp_port"
              type="number"
              placeholder="587"
              class="mt-1"
            />
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.commonPorts587Tls465Ssl25NoEncryption') }}
            </p>
          </div>

          <div>
            <Label
              for="smtp-user"
              class="block text-sm font-medium"
            > {{ t('ui.smtpUsername') }} </Label>
            <Input
              id="smtp-user"
              v-model="emailConfig.smtp_user"
              :disabled="clearPassword"
              type="text"
              placeholder="your-email@example.com"
              class="mt-1"
              autocomplete="off"
              data-lpignore="true"
              data-1p-ignore="true"
              data-form-type="other"
            />
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.usuallyYourEmailAddress') }}
            </p>
          </div>

          <div>
            <Label
              for="smtp-password"
              class="block text-sm font-medium"
            > {{ t('ui.smtpPassword') }} </Label>
            <div class="mt-1">
              <Input
                id="smtp-password"
                v-model="emailConfig.smtp_password"
                :disabled="clearPassword"
                masked
                :placeholder="smtpPasswordIsSet ? t('ui.setLeaveEmptyToKeepUnchanged') : t('ui.enterPassword')"
              />
            </div>
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.emailPasswordOrAppSpecificPassword') }}
            </p>
            <label
              v-if="smtpPasswordIsSet && canEdit"
              class="mt-2 flex items-center gap-2 text-sm"
            >
              <input
                v-model="clearPassword"
                type="checkbox"
              >
              {{ t('ui.smtpClearSavedLogin') }}
            </label>
          </div>

          <div>
            <Label
              for="smtp-from-email"
              class="block text-sm font-medium"
            > {{ t('ui.senderEmail') }} </Label>
            <Input
              id="smtp-from-email"
              v-model="emailConfig.smtp_from_email"
              type="email"
              placeholder="noreply@example.com"
              class="mt-1"
            />
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.emailAddressShownAsTheSender') }}
            </p>
          </div>

          <div>
            <Label
              for="smtp-from-name"
              class="block text-sm font-medium"
            > {{ t('ui.senderName') }} </Label>
            <Input
              id="smtp-from-name"
              v-model="emailConfig.smtp_from_name"
              type="text"
              placeholder="Aether"
              class="mt-1"
            />
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.nameShownAsTheSender') }}
            </p>
          </div>

          <div>
            <Label
              for="smtp-encryption"
              class="block text-sm font-medium mb-2"
            > {{ t('ui.encryptionMethod') }} </Label>
            <Select
              v-model="smtpEncryption"
              :disabled="!canEdit || !configReady || smtpSaveLoading"
            >
              <SelectTrigger
                id="smtp-encryption"
                class="mt-1"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="ssl">
                  {{ t('ui.sslImplicitEncryption') }}
                </SelectItem>
                <SelectItem value="tls">
                  TLS / STARTTLS
                </SelectItem>
                <SelectItem value="none">
                  {{ t('ui.noEncryption') }}
                </SelectItem>
              </SelectContent>
            </Select>
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.sslIsRecommendedForGmailAndSimilarServices') }}
            </p>
          </div>
        </fieldset>
      </CardSection>

      <!-- 注册邮箱验证 -->
      <CardSection
        :title="t('ui.registrationEmailVerification')"
        :description="t('ui.controlEmailVerificationRequirementsAndSuffixRestrictionsDuringUserRegistration')"
      >
        <template #actions>
          <Button
            v-if="canEdit"
            size="sm"
            :disabled="!configReady || emailVerificationSaveLoading"
            @click="saveEmailVerificationConfig"
          >
            {{ emailVerificationSaveLoading ? t('ui.saving') : t('ui.save') }}
          </Button>
        </template>
        <div class="space-y-6">
          <!-- 第一行：需要邮箱验证 + 后缀限制模式 -->
          <div class="grid grid-cols-1 md:grid-cols-2 gap-6">
            <!-- 需要邮箱验证 -->
            <div class="flex items-center justify-between h-full">
              <div>
                <Label
                  for="require-email-verification"
                  class="block text-sm font-medium cursor-pointer"
                  :class="{ 'text-muted-foreground': !smtpConfigured }"
                > {{ t('ui.requireEmailVerification') }} </Label>
                <p class="mt-1 text-xs text-muted-foreground">
                  <template v-if="!smtpConfigured">
                    {{ t('ui.smtpServiceMustBeConfiguredFirst') }}
                  </template>
                  <template v-else>
                    {{ t('ui.whenEnabledUsersMustVerifyEmailDuringRegistration') }}
                  </template>
                </p>
              </div>
              <Switch
                id="require-email-verification"
                v-model="requireEmailVerification"
                :disabled="!canEdit || !smtpConfigured"
              />
            </div>

            <!-- 后缀限制模式 -->
            <div>
              <Label
                for="email-suffix-mode"
                class="block text-sm font-medium mb-2"
              > {{ t('ui.suffixRestrictionMode') }} </Label>
              <Select
                v-model="emailConfig.email_suffix_mode"
                :disabled="!canEdit || !requireEmailVerification"
              >
                <SelectTrigger
                  id="email-suffix-mode"
                  class="mt-1"
                  :disabled="!canEdit || !requireEmailVerification"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="none">
                    {{ t('ui.noRestrictionAllowAllEmails') }}
                  </SelectItem>
                  <SelectItem value="whitelist">
                    {{ t('ui.whitelistOnlyAllowListedSuffixes') }}
                  </SelectItem>
                  <SelectItem value="blacklist">
                    {{ t('ui.blacklistRejectListedSuffixes') }}
                  </SelectItem>
                </SelectContent>
              </Select>
              <p class="mt-1 text-xs text-muted-foreground">
                <template v-if="emailConfig.email_suffix_mode === 'none'">
                  {{ t('ui.doNotRestrictEmailSuffixesAllEmailsCanRegister') }}
                </template>
                <template v-else-if="emailConfig.email_suffix_mode === 'whitelist'">
                  {{ t('ui.onlyEmailsWithListedSuffixesCanRegister') }}
                </template>
                <template v-else>
                  {{ t('ui.rejectEmailsWithListedSuffixes') }}
                </template>
              </p>
            </div>
          </div>

          <!-- 第二行：邮箱后缀列表 -->
          <div v-if="emailConfig.email_suffix_mode !== 'none'">
            <Label
              for="email-suffix-list"
              class="block text-sm font-medium mb-2"
            > {{ t('ui.emailSuffixList') }} </Label>
            <Input
              id="email-suffix-list"
              v-model="emailSuffixListStr"
              placeholder="gmail.com, outlook.com, qq.com"
              class="mt-1"
            />
            <p class="mt-1 text-xs text-muted-foreground">
              {{ t('ui.commaSeparatedForExampleGmailComOutlookComQqCom') }}
            </p>
          </div>
        </div>
      </CardSection>

      <!-- 邮件模板配置 -->
      <CardSection
        :title="t('ui.emailTemplates')"
        :description="t('ui.configureHtmlTemplatesForDifferentEmailTypes')"
      >
        <template #actions>
          <Button
            v-if="canEdit"
            size="sm"
            :disabled="!configReady || templateSaveLoading"
            @click="handleSaveTemplate"
          >
            {{ templateSaveLoading ? t('ui.saving') : t('ui.save') }}
          </Button>
        </template>

        <!-- 当前模板编辑区 -->
        <div
          v-if="currentTemplate"
          class="space-y-4"
        >
          <!-- 模板类型选择 + 可用变量 -->
          <div class="flex items-center justify-between gap-4 flex-wrap">
            <div class="flex items-center border-b border-border">
              <button
                v-for="tpl in templateTypes"
                :key="tpl.type"
                class="px-4 py-2 text-sm font-medium transition-colors relative"
                :class="activeTemplateType === tpl.type
                  ? 'text-foreground'
                  : 'text-muted-foreground hover:text-foreground'"
                @click="handleTemplateTypeChange(tpl.type)"
              >
                {{ tpl.name }}
                <span
                  v-if="tpl.is_custom"
                  class="ml-1 text-xs opacity-70"
                >{{ t('ui.customized') }}</span>
                <span
                  v-if="activeTemplateType === tpl.type"
                  class="absolute bottom-0 left-0 right-0 h-0.5 bg-primary"
                />
              </button>
            </div>
            <div class="text-xs text-muted-foreground">
              {{ t('ui.availableVariables') }} <code
                v-for="(v, i) in currentTemplate.variables"
                :key="v"
                class="mx-0.5 px-1.5 py-0.5 bg-muted rounded text-foreground"
              >{{ formatVariable(v) }}<span v-if="i < currentTemplate.variables.length - 1">,</span></code>
            </div>
          </div>

          <!-- 邮件主题 -->
          <div>
            <Label
              for="template-subject"
              class="block text-sm font-medium"
            > {{ t('ui.emailSubject') }} </Label>
            <Input
              id="template-subject"
              v-model="templateSubject"
              type="text"
              :placeholder="currentTemplate.default_subject || t('auth.register.verificationCode')"
              class="mt-1"
            />
          </div>

          <!-- HTML 模板编辑 -->
          <div>
            <Label
              for="template-html"
              class="block text-sm font-medium"
            > {{ t('ui.htmlTemplate') }} </Label>
            <textarea
              id="template-html"
              v-model="templateHtml"
              rows="12"
              class="mt-1 w-full font-mono text-sm bg-muted/30 border border-border rounded-md p-3 focus:outline-none focus:ring-2 focus:ring-primary focus:border-transparent resize-y"
              :placeholder="currentTemplate.default_html || '<!DOCTYPE html>...'"
              spellcheck="false"
            />
          </div>

          <!-- 操作按钮 -->
          <div class="flex gap-2">
            <Button
              variant="outline"
              size="sm"
              :disabled="previewLoading"
              @click="handlePreviewTemplate"
            >
              {{ previewLoading ? t('common.loading') : t('site.home.preview') }}
            </Button>
            <Button
              variant="outline"
              size="sm"
              :disabled="!canEdit || !configReady || !currentTemplate.is_custom"
              @click="handleResetTemplate"
            >
              {{ t('ui.resetToDefault') }}
            </Button>
          </div>
        </div>

        <!-- 加载中状态 -->
        <div
          v-else-if="templateLoading"
          class="py-8 text-center text-muted-foreground"
        >
          {{ t('ui.loadingTemplate') }}
        </div>
      </CardSection>

      <!-- 预览对话框 -->
      <Dialog
        v-model:open="previewDialogOpen"
        no-padding
        max-width="xl"
      >
        <!-- 自定义窗口布局 -->
        <div class="flex flex-col max-h-[80vh]">
          <!-- 窗口标题栏 -->
          <div class="flex items-center justify-between px-4 py-2.5 bg-muted/50 border-b border-border/50 flex-shrink-0">
            <div class="flex items-center gap-3">
              <button
                type="button"
                class="flex gap-1.5 group"
                :title="t('ui.close')"
                @click="previewDialogOpen = false"
              >
                <div class="w-2.5 h-2.5 rounded-full bg-red-400/80 group-hover:bg-red-500" />
                <div class="w-2.5 h-2.5 rounded-full bg-yellow-400/80" />
                <div class="w-2.5 h-2.5 rounded-full bg-green-400/80" />
              </button>
              <span class="text-sm font-medium text-foreground/80">{{ t('ui.emailPreview') }}</span>
            </div>
            <div class="text-xs text-muted-foreground font-mono">
              {{ currentTemplate?.name || t('ui.templates') }}
            </div>
          </div>

          <!-- 邮件头部信息 -->
          <div class="px-4 py-3 bg-muted/30 border-b border-border/30 space-y-1.5 flex-shrink-0">
            <div class="flex items-center gap-2 text-sm">
              <span class="text-muted-foreground w-14">{{ t('ui.subject') }}</span>
              <span class="font-medium text-foreground">{{ templateSubject || t('ui.noSubject') }}</span>
            </div>
            <div class="flex items-center gap-2 text-sm">
              <span class="text-muted-foreground w-14">{{ t('ui.recipientbd19bfc') }}</span>
              <span class="text-foreground/80">example@example.com</span>
            </div>
          </div>

          <!-- 邮件内容区域 - 直接显示邮件模板 -->
          <div class="flex-1 overflow-auto">
            <iframe
              v-if="previewHtml"
              ref="previewIframe"
              :srcdoc="previewHtml"
              class="w-full border-0"
              style="min-height: 400px;"
              sandbox="allow-same-origin"
              @load="adjustIframeHeight"
            />
          </div>
        </div>
      </Dialog>
    </div>
  </PageContainer>
</template>

<script setup lang="ts">
import { useI18n } from '@/i18n'
const { t } = useI18n()

import { ref, computed, onMounted, watch } from 'vue'
import Button from '@/components/ui/button.vue'
import Input from '@/components/ui/input.vue'
import Label from '@/components/ui/label.vue'
import Switch from '@/components/ui/switch.vue'
import Select from '@/components/ui/select.vue'
import SelectTrigger from '@/components/ui/select-trigger.vue'
import SelectValue from '@/components/ui/select-value.vue'
import SelectContent from '@/components/ui/select-content.vue'
import SelectItem from '@/components/ui/select-item.vue'
import Dialog from '@/components/ui/dialog/Dialog.vue'
import { PageHeader, PageContainer, CardSection } from '@/components/layout'
import { useToast } from '@/composables/useToast'
import { adminApi, type EmailTemplateInfo } from '@/api/admin'
import apiClient from '@/api/client'
import { useAuthStore } from '@/stores/auth'
import { parseApiError } from '@/utils/errorParser'
import { log } from '@/utils/logger'

const { success, error } = useToast()
const auth = useAuthStore()
const canEdit = computed(() => auth.canOperateAdmin)
const configReady = ref(false)
const clearPassword = ref(false)

interface EmailConfig {
  // SMTP 邮件配置
  smtp_host: string | null
  smtp_port: number
  smtp_user: string | null
  smtp_password: string | null
  smtp_use_tls: boolean
  smtp_use_ssl: boolean
  smtp_from_email: string | null
  smtp_from_name: string
  // 注册邮箱限制
  email_suffix_mode: 'none' | 'whitelist' | 'blacklist'
  email_suffix_list: string[]
}

const smtpSaveLoading = ref(false)
const emailVerificationSaveLoading = ref(false)
const testSmtpLoading = ref(false)
const smtpPasswordIsSet = ref(false)
const requireEmailVerification = ref(false) // 是否开启了邮箱验证
const smtpConfigured = ref(false) // SMTP 是否已配置

// 邮件模板相关状态
const templateLoading = ref(false)
const templateSaveLoading = ref(false)
const previewLoading = ref(false)
const previewDialogOpen = ref(false)
const previewHtml = ref('')
const templateTypes = ref<EmailTemplateInfo[]>([])
const activeTemplateType = ref('verification')
const templateSubject = ref('')
const templateHtml = ref('')
const previewIframe = ref<HTMLIFrameElement | null>(null)

// 当前选中的模板
const currentTemplate = computed(() => {
  return templateTypes.value.find(t => t.type === activeTemplateType.value)
})

// 格式化变量显示（避免 Vue 模板中的双花括号语法冲突）
function formatVariable(name: string): string {
  return `{{${name}}}`
}

// 调整 iframe 高度以适应内容
function adjustIframeHeight() {
  if (previewIframe.value) {
    try {
      const doc = previewIframe.value.contentDocument || previewIframe.value.contentWindow?.document
      if (doc && doc.body) {
        // 获取内容实际高度，添加一点余量
        const height = doc.body.scrollHeight + 20
        // 限制最大高度为视口的 70%
        const maxHeight = window.innerHeight * 0.7
        previewIframe.value.style.height = `${Math.min(height, maxHeight)}px`
      }
    } catch {
      // 跨域限制时使用默认高度
      previewIframe.value.style.height = '500px'
    }
  }
}

function emptyEmailConfig(): EmailConfig {
  return {
    // SMTP 邮件配置
    smtp_host: null,
    smtp_port: 587,
    smtp_user: null,
    smtp_password: null,
    smtp_use_tls: true,
    smtp_use_ssl: false,
    smtp_from_email: null,
    smtp_from_name: 'Aether',
    // 注册邮箱限制
    email_suffix_mode: 'none',
    email_suffix_list: [],
  }
}

const emailConfig = ref<EmailConfig>(emptyEmailConfig())

// 计算属性：邮箱后缀列表数组和字符串之间的转换
const emailSuffixListStr = computed({
  get: () => emailConfig.value.email_suffix_list.join(', '),
  set: (val: string) => {
    emailConfig.value.email_suffix_list = val
      .split(',')
      .map(s => s.trim().toLowerCase())
      .filter(s => s.length > 0)
  }
})

// 计算属性：SMTP 加密方式（ssl/tls/none）
const smtpEncryption = computed({
  get: () => {
    if (emailConfig.value.smtp_use_ssl) return 'ssl'
    if (emailConfig.value.smtp_use_tls) return 'tls'
    return 'none'
  },
  set: (val: string) => {
    emailConfig.value.smtp_use_ssl = val === 'ssl'
    emailConfig.value.smtp_use_tls = val === 'tls'
  }
})

onMounted(async () => {
  await Promise.all([
    loadEmailConfig(),
    loadEmailTemplates(),
  ])
})

watch(() => auth.user?.id, () => {
  // A form loaded for the previous identity cannot be submitted by its successor.
  configReady.value = false
  emailConfig.value = emptyEmailConfig()
  smtpPasswordIsSet.value = false
  smtpConfigured.value = false
  requireEmailVerification.value = false
  clearPassword.value = false
})

async function saveEmailVerificationConfig() {
  if (!canEdit.value || !configReady.value || emailVerificationSaveLoading.value) return
  emailVerificationSaveLoading.value = true
  try {
    const configItems = [
      {
        key: 'require_email_verification',
        value: requireEmailVerification.value,
        description: '是否需要邮箱验证'
      },
      {
        key: 'email_suffix_mode',
        value: emailConfig.value.email_suffix_mode,
        description: '邮箱后缀限制模式'
      },
      {
        key: 'email_suffix_list',
        value: emailConfig.value.email_suffix_list,
        description: '邮箱后缀列表'
      },
    ]

    await Promise.all(
      configItems.map(item =>
        adminApi.updateSystemConfig(item.key, item.value, item.description)
      )
    )
    success(t('ui.configurationSaved'))
  } catch (err) {
    error(parseApiError(err, t('ui.failedToSaveConfiguration')))
    log.error('保存邮箱验证配置失败:', err)
  } finally {
    emailVerificationSaveLoading.value = false
  }
}

async function loadEmailTemplates() {
  templateLoading.value = true
  try {
    const response = await adminApi.getEmailTemplates()
    templateTypes.value = response.templates

    // 设置第一个模板为当前模板
    if (response.templates.length > 0) {
      const firstTemplate = response.templates[0]
      activeTemplateType.value = firstTemplate.type
      templateSubject.value = firstTemplate.subject
      templateHtml.value = firstTemplate.html
    }
  } catch (err) {
    error(t('ui.failedToLoadEmailTemplate'))
    log.error('加载邮件模板失败:', err)
  } finally {
    templateLoading.value = false
  }
}

function handleTemplateTypeChange(type: string) {
  activeTemplateType.value = type
  const template = templateTypes.value.find(t => t.type === type)
  if (template) {
    templateSubject.value = template.subject
    templateHtml.value = template.html
  }
}

async function handleSaveTemplate() {
  if (!canEdit.value || !configReady.value || templateSaveLoading.value) return
  templateSaveLoading.value = true
  try {
    await adminApi.updateEmailTemplate(activeTemplateType.value, {
      subject: templateSubject.value,
      html: templateHtml.value
    })

    // 更新本地状态
    const idx = templateTypes.value.findIndex(t => t.type === activeTemplateType.value)
    if (idx !== -1) {
      templateTypes.value[idx].subject = templateSubject.value
      templateTypes.value[idx].html = templateHtml.value
      templateTypes.value[idx].is_custom = true
    }

    success(t('ui.templateSaved'))
  } catch (err) {
    error(t('ui.failedToSaveTemplate'))
    log.error('保存模板失败:', err)
  } finally {
    templateSaveLoading.value = false
  }
}

async function handlePreviewTemplate() {
  previewLoading.value = true
  try {
    const response = await adminApi.previewEmailTemplate(activeTemplateType.value, {
      html: templateHtml.value
    })
    previewHtml.value = response.html
    previewDialogOpen.value = true
  } catch (err) {
    error(t('ui.failedToPreviewTemplate'))
    log.error('预览模板失败:', err)
  } finally {
    previewLoading.value = false
  }
}

async function handleResetTemplate() {
  if (!canEdit.value || !configReady.value) return
  try {
    const response = await adminApi.resetEmailTemplate(activeTemplateType.value)

    // 更新本地状态
    const idx = templateTypes.value.findIndex(t => t.type === activeTemplateType.value)
    if (idx !== -1) {
      templateTypes.value[idx].subject = response.template.subject
      templateTypes.value[idx].html = response.template.html
      templateTypes.value[idx].is_custom = false
    }

    templateSubject.value = response.template.subject
    templateHtml.value = response.template.html

    success(t('ui.templateResetToDefault'))
  } catch (err) {
    error(t('ui.failedToResetTemplate'))
    log.error('重置模板失败:', err)
  }
}

async function loadEmailConfig() {
  const current = apiClient.captureSession()
  try {
    const configKeys = [
      // SMTP 邮件配置
      'smtp_host',
      'smtp_port',
      'smtp_user',
      'smtp_password',
      'smtp_use_tls',
      'smtp_use_ssl',
      'smtp_from_email',
      'smtp_from_name',
      // 注册邮箱限制
      'email_suffix_mode',
      'email_suffix_list',
    ]
    const configs = await adminApi.getAllSystemConfigs({ cacheTtlMs: 30_000 })
    if (!current()) return
    const configsByKey = new Map(configs.map(config => [config.key, config]))
    const required = configsByKey.get('require_email_verification')?.value
    requireEmailVerification.value = typeof required === 'number' ? required !== 0
      : ['true', '1', 'yes', 'on'].includes(String(required).trim().toLowerCase())

    for (const key of configKeys) {
      const response = configsByKey.get(key)
      if (!response) continue
      // 特殊处理敏感字段：只记录是否已设置，不填充值
      if (key === 'smtp_password') {
        smtpPasswordIsSet.value = response.is_set === true
        // 不设置 smtp_password 的值，保持为 null
      } else if (response.value !== null && response.value !== undefined) {
        (emailConfig.value as Record<string, unknown>)[key] = response.value
      }
    }
    smtpConfigured.value = !!emailConfig.value.smtp_host?.trim() && !!emailConfig.value.smtp_from_email?.trim()
    configReady.value = true
  } catch (err) {
    if (!current()) return
    error(t('ui.failedToLoadEmailConfiguration'))
    log.error('加载邮件配置失败:', err)
  }
}

// 保存 SMTP 配置
async function saveSmtpConfig() {
  if (!canEdit.value || !configReady.value || smtpSaveLoading.value || testSmtpLoading.value) return
  const current = apiClient.captureSession()
  const form = emailConfig.value
  smtpSaveLoading.value = true
  try {
    const result = await adminApi.saveSmtpSettings({
      smtp_host: form.smtp_host?.trim() || '',
      smtp_port: form.smtp_port,
      smtp_user: clearPassword.value ? null : form.smtp_user?.trim() || null,
      smtp_use_tls: form.smtp_use_tls,
      smtp_use_ssl: form.smtp_use_ssl,
      smtp_from_email: form.smtp_from_email?.trim() || '',
      smtp_from_name: form.smtp_from_name,
      ...(clearPassword.value ? { clear_password: true }
        : form.smtp_password ? { smtp_password: form.smtp_password } : {}),
    })
    if (!current() || !canEdit.value) return
    smtpPasswordIsSet.value = result.password_is_set
    smtpConfigured.value = result.email_configured
    if (clearPassword.value) form.smtp_user = null
    clearPassword.value = false
    form.smtp_password = null
    success(t('ui.smtpConfigurationSaved'))
  } catch (err) {
    if (current()) error(parseApiError(err, t('ui.failedToSaveConfiguration')))
  } finally {
    smtpSaveLoading.value = false
  }
}

// 测试 SMTP 连接
async function handleTestSmtp() {
  if (!canEdit.value || !configReady.value || smtpSaveLoading.value || testSmtpLoading.value || clearPassword.value) return
  const current = apiClient.captureSession()
  testSmtpLoading.value = true

  try {
    // 如果没有输入新密码，不发送（后端会使用数据库中的密码）
    const result = await adminApi.testSmtpConnection({
      smtp_host: emailConfig.value.smtp_host,
      smtp_port: emailConfig.value.smtp_port,
      smtp_user: emailConfig.value.smtp_user,
      smtp_password: emailConfig.value.smtp_password || undefined,
      smtp_use_tls: emailConfig.value.smtp_use_tls,
      smtp_use_ssl: emailConfig.value.smtp_use_ssl,
      smtp_from_email: emailConfig.value.smtp_from_email,
      smtp_from_name: emailConfig.value.smtp_from_name
    })
    if (!current()) return
    if (result.success) {
      success(t('ui.smtpConnectionTestSucceeded'))
    } else {
      error(result.message || t('ui.unknownError'), t('ui.smtpConnectionTestFailed'))
    }
  } catch (err: unknown) {
    if (!current()) return
    error(parseApiError(err, t('ui.unknownError')), t('ui.smtpConnectionTestFailed'))
  } finally {
    testSmtpLoading.value = false
  }
}

</script>
