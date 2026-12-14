import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import Dialog from './Dialog'
import DialogHeader from './DialogHeader'
import DialogBody from './DialogBody'
import DialogFooter from './DialogFooter'
import DialogActions from './DialogActions'
import { Button, AnimatedCheckbox } from '@/components/buttons'
import { Dropdown, DropdownOption, LoadingIndicator } from '@/components/common'
import { Icon, info, warning, error as errorIcon } from '@/components/icons'
import { HookInspection, HookOptions } from '@/types'

export interface SmokeHookOptionsDialogProps {
  visible: boolean
  gameId: string | null
  gameTitle: string
  onClose: () => void
  onConfirm: (options: HookOptions) => void
}

const describeAuto = (inspection: HookInspection): string => {
  const { method, dll, is_fallback } = inspection.auto_pick
  if (method === 'self_hook') return `self-hook as ${dll}`
  return is_fallback ? `detected: ${dll}, fallback` : `detected: ${dll}`
}

/**
 * Shown before installing SmokeAPI in hook mode.
 * Lets the user keep the automatic proxy DLL or pick one manually.
 */
const SmokeHookOptionsDialog = ({
  visible,
  gameId,
  gameTitle,
  onClose,
  onConfirm,
}: SmokeHookOptionsDialogProps) => {
  const [inspection, setInspection] = useState<HookInspection | null>(null)
  const [loading, setLoading] = useState(false)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [selected, setSelected] = useState('')
  const [overwriteConfirmed, setOverwriteConfirmed] = useState(false)

  useEffect(() => {
    if (!visible || !gameId) return

    let cancelled = false
    setLoading(true)
    setLoadError(null)
    setInspection(null)
    setSelected('')
    setOverwriteConfirmed(false)

    invoke<HookInspection>('inspect_smoke_hook', { gameId })
      .then((result) => {
        if (cancelled) return
        setInspection(result)
        setSelected(
          result.last_choice && result.selectable.includes(result.last_choice)
            ? result.last_choice
            : ''
        )
      })
      .catch((err) => {
        if (!cancelled) setLoadError(String(err))
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })

    return () => {
      cancelled = true
    }
  }, [visible, gameId])

  const conflict =
    inspection !== null && selected !== '' && inspection.existing.includes(selected)

  const chosenDll = selected || inspection?.auto_pick.dll || ''
  const overrideStem = chosenDll.replace(/\.dll$/, '')

  const dropdownOptions: DropdownOption<string>[] = inspection
    ? [
        { value: '', label: `Automatic (${describeAuto(inspection)})` },
        ...inspection.selectable.map((dll) => ({ value: dll, label: dll })),
      ]
    : []

  const canInstall =
    !loading && !loadError && inspection !== null && (!conflict || overwriteConfirmed)

  const handleConfirm = () => {
    if (!canInstall) return
    onConfirm({
      proxy: selected === '' ? { mode: 'auto' } : { mode: 'manual', dll: selected },
      allow_overwrite: conflict && overwriteConfirmed,
    })
  }

  return (
    <Dialog visible={visible} onClose={onClose} size="medium">
      <DialogHeader onClose={onClose} hideCloseButton={true}>
        <h3>Hook Mode Options</h3>
      </DialogHeader>

      <DialogBody>
        <div className="smoke-hook-content">
          <p className="smoke-hook-game">
            <strong>{gameTitle}</strong>
          </p>

          {loading && (
            <LoadingIndicator size="small" message="Inspecting game executable..." />
          )}

          {loadError && (
            <div className="smoke-hook-error">
              <Icon name={errorIcon} variant="solid" size="md" />
              <span>{loadError}</span>
            </div>
          )}

          {inspection && (
            <>
              <div className="smoke-hook-info">
                <div className="smoke-hook-info-row">
                  <span className="smoke-hook-info-label">Executable</span>
                  <span className="smoke-hook-info-value">{inspection.exe}</span>
                </div>
                <div className="smoke-hook-info-row">
                  <span className="smoke-hook-info-label">Architecture</span>
                  <span className="smoke-hook-info-value">
                    {inspection.is_64bit ? '64-bit' : '32-bit'}
                  </span>
                </div>
              </div>

              <Dropdown
                label="Proxy DLL"
                description="Automatic scans the game's imports. Pick a DLL manually if the automatic choice doesn't work."
                value={selected}
                options={dropdownOptions}
                onChange={(value) => {
                  setSelected(value)
                  setOverwriteConfirmed(false)
                }}
              />

              {conflict && (
                <div className="smoke-hook-conflict">
                  <div className="smoke-hook-warning">
                    <Icon name={warning} variant="solid" size="md" />
                    <span>
                      The game already ships {selected}. It will be backed up and restored
                      on uninstall.
                    </span>
                  </div>
                  <AnimatedCheckbox
                    checked={overwriteConfirmed}
                    onChange={() => setOverwriteConfirmed(!overwriteConfirmed)}
                    label={`Overwrite existing ${selected}`}
                    sublabel="The original file is kept as a backup and put back when you uninstall."
                  />
                </div>
              )}

              <div className="smoke-hook-note">
                <Icon name={info} variant="solid" size="md" />
                <span>
                  Launch option:{' '}
                  <code>WINEDLLOVERRIDES="{overrideStem}=n,b" %command%</code>
                </span>
              </div>
            </>
          )}
        </div>
      </DialogBody>

      <DialogFooter>
        <DialogActions>
          <Button variant="secondary" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" onClick={handleConfirm} disabled={!canInstall}>
            Install
          </Button>
        </DialogActions>
      </DialogFooter>
    </Dialog>
  )
}

export default SmokeHookOptionsDialog
