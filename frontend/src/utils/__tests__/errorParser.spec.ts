import { afterEach, beforeEach, describe, expect, it } from 'vitest'

import { setI18nLocale } from '@/i18n'
import { getErrorMessage, readApiErrorMessage } from '@/types/apiError'
import { extractErrorMessage, extractErrorType } from '@/utils/error'
import { parseApiError, parseTestModelError, parseUpstreamModelError } from '@/utils/errorParser'

beforeEach(() => setI18nLocale('zh-CN'))
afterEach(() => setI18nLocale('zh-CN'))

describe('shared console errors', () => {
  it.each([
    { detail: 'example' },
    { detail: { message: 'example' } },
    { error: 'example' },
    { error: { message: 'example' }, detail: 'older message' },
    { message: 'example' },
  ])('uses the same display message across clients for %j', data => {
    const error = { response: { data } }
    expect(readApiErrorMessage(data)).toBe('example')
    for (const parse of [getErrorMessage, extractErrorMessage, parseApiError]) {
      expect(parse(error)).toBe('example')
    }
  })

  it('keeps typed errors available for callers and does not stringify arbitrary detail', () => {
    const error = { response: { data: { error: { type: 'validation_error', message: 'bad input' } } } }
    expect(extractErrorType(error)).toBe('validation_error')
    expect(getErrorMessage(error)).toBe('bad input')
    const unknown = { response: { data: { detail: { internal: 'not a public message' } } } }
    expect(getErrorMessage(unknown, 'fallback')).toBe('fallback')
    expect(parseApiError(unknown, 'fallback')).toBe('fallback')
  })

  it('preserves validation feedback alongside a normalized HTTP error', () => {
    const error = { type: 'invalid_request', message: 'Bad Request' }
    const detail = [{ msg: 'name is required' }, { msg: 'amount must be positive' }]
    expect(readApiErrorMessage({ error, detail })).toBe('name is required\namount must be positive')
    expect(readApiErrorMessage({ error, detail: [] })).toBe('Bad Request')
  })

  it('skips malformed fields and returns only text even for mixed validation arrays', () => {
    const error = { response: { data: { detail: [
      null, {}, { msg: 2 }, { message: 'first' },
      { type: 'unknown', loc: 'bad location', msg: 'second' },
      { type: 'constructor', loc: ['body', 'toString'], msg: 'third' },
    ] } } }
    expect(getErrorMessage(error)).toBe('first\nsecond\nthird')
    expect(parseApiError(error)).toBe('first\nsecond\ntoString: third')
    expect(readApiErrorMessage({ error: { message: 3 }, message: 'fallback' })).toBe('fallback')
  })
})

describe('errorParser', () => {
  it('normalizes reused refresh token errors from legacy string details', () => {
    const error = {
      response: {
        data: {
          detail: "token refresh 失败: {'message': 'Your refresh token has already been used to generate a new access token. Please try signing in again.', 'type': 'invalid_request_error', 'param': None, 'code': 'refresh_token_reused'}",
        },
      },
    }

    expect(parseApiError(error, 'Token 刷新失败')).toBe(
      'Token 刷新失败：refresh_token 已被使用并轮换，请重新登录授权',
    )
  })

  it('keeps normalized Chinese refresh failures intact', () => {
    const error = {
      response: {
        data: {
          detail: 'Token 刷新失败：refresh_token 已被使用并轮换，请重新登录授权',
        },
      },
    }

    expect(parseApiError(error, 'Token 刷新失败')).toBe(
      'Token 刷新失败：refresh_token 已被使用并轮换，请重新登录授权',
    )
  })

  it('normalizes expired refresh token errors', () => {
    const error = {
      response: {
        data: {
          detail: '{"error":{"message":"Could not validate your refresh token. Please try signing in again.","type":"invalid_request_error","code":"refresh_token_expired"}}',
        },
      },
    }

    expect(parseApiError(error, 'Token 刷新失败')).toBe(
      'Token 刷新失败：refresh_token 无效、已过期或已撤销，请重新登录授权',
    )
  })

  it.each(['保存', '删除', '12 分钟', '  保存\n删除  ', ' \n '])('preserves raw API message %j', (message) => {
    setI18nLocale('en-US')
    for (const data of [
      { detail: message },
      { error: { message } },
      { message },
      { detail: { message } },
    ]) {
      expect(parseApiError({ response: { data } })).toBe(message)
    }
    expect(parseApiError(new Error(message))).toBe(message)
  })

  it('translates local fallback messages without rewriting caller fallbacks', () => {
    setI18nLocale('en-US')
    expect(parseApiError(undefined)).toBe('Operation failed')
    expect(parseApiError(undefined, '保存')).toBe('保存')
    expect(parseApiError({})).toBe('Cannot connect to the server. Check your network connection.')
  })

  it('formats known validation errors in English and preserves unknown error content', () => {
    setI18nLocale('en-US')
    expect(parseApiError({ response: { data: { detail: [
      { loc: ['body', 'username'], type: 'string_too_short', msg: '保存', ctx: { min_length: 5 } },
      { loc: ['body', 'custom', '保存'], type: 'value_error', msg: '  删除  ' },
    ] } } })).toBe('Username: Must contain at least 5 characters\ncustom.保存:   删除  ')
  })

  it('translates recognized token failures and preserves their unknown reason', () => {
    setI18nLocale('en-US')
    expect(parseApiError(new Error('refresh_token_reused')))
      .toBe('Token refresh failed: refresh_token has already been used and rotated. Sign in again.')
    expect(parseApiError(new Error('Token refresh failed: 保存'))).toBe('Token refresh failed: 保存')
  })

  it('translates model test HTTP failures while retaining server error messages', () => {
    setI18nLocale('en-US')
    expect(parseTestModelError({ data: { response: { status_code: 503 } } })).toBe('Server error: HTTP 503')
    expect(parseTestModelError({ data: { response: { status_code: 401, error: { message: '保存' } } } })).toBe('保存')
    expect(parseTestModelError({ error: '删除' })).toBe('删除')
  })

  it('translates upstream status descriptions while preserving unknown API content', () => {
    setI18nLocale('en-US')
    expect(parseUpstreamModelError('HTTP 401: {"error":{"message":"保存"}}')).toBe('The key is invalid or expired: 保存')
    expect(parseUpstreamModelError('HTTP 400: {"message":"删除"}')).toBe('删除')
    expect(parseUpstreamModelError('12 分钟')).toBe('12 分钟')
    expect(parseUpstreamModelError('Request error: timeout')).toBe('Request timed out. The upstream service responded too slowly.')
  })
})
