import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'

const source = readFileSync(new URL('../start.bat', import.meta.url), 'utf8')

test('start.bat keeps REM lines ASCII for cmd.exe', () => {
  for (const line of source.split(/\r?\n/)) {
    if (/^\s*rem\b/i.test(line)) assert.doesNotMatch(line, /[^\x00-\x7f]/)
  }
})

test('start.bat reaches artifact checks', {
  skip: process.platform !== 'win32',
}, (t) => {
  const cwd = mkdtempSync(join(tmpdir(), 'worksinan-start-'))
  t.after(() => rmSync(cwd, { recursive: true, force: true }))
  mkdirSync(join(cwd, 'app', 'node_modules'), { recursive: true })
  // Keep the command lines for cmd to parse, but never stop processes or build.
  const fixture = source.replace(/^powershell /gim, 'echo ')
  writeFileSync(join(cwd, 'start.bat'), fixture)
  for (const windowsHide of [true, false]) {
    const result = spawnSync('cmd.exe', ['/d', '/c', 'start.bat'], {
      cwd, windowsHide, encoding: 'utf8', timeout: 15000,
    })
    assert.ifError(result.error)
    assert.equal(result.stderr, '')
    assert.equal(result.status, 1) // The temporary directory has no release exe.
    assert.match(result.stdout, /\[4\/5\]/)
    assert.doesNotMatch(result.stdout, /\[5\/5\]/)
  }
})
