// The network feature: the Packet Viewer (packetViewer.tsx) and its settings.

import { effect } from '../../base/signals';
import { registerCommand } from '../../platform/commands';
import { getSetting, registerConfiguration } from '../../platform/configuration';
import { registerEditorType, registerMenuItem } from '../../platform/contributions';
import { status as targetStatus } from '../console/consoleService';
import { PORTS_SETTING, packets, redissect, refreshStatus } from './capture';
import { PACKET_VIEWER, PacketViewer, showPacketViewer } from './packetViewer';
import { packSettingsSection } from '../packs/manifest';

export function activateNetwork(): void {
  registerConfiguration({
    id: 'network', title: 'Packet Viewer', order: 17, parent: packSettingsSection('ps2'), properties: {
      [PORTS_SETTING]: {
        type: 'object', default: {},
        description: 'The ports the Packet Viewer knows the online servers by, where they differ from Code Designer\'s multiplayer server\'s: {"MUIS": 10071, "MAS": 10078, "MLS": 10075, "DME": 10070, "NAT": 10069, "DNAS": 443, "DNS": 53}. Traffic on the Medius ones (MUIS, MAS, MLS, DME, NAT) is read as SCERT records.',
      },
    },
  });
  registerEditorType({ typeId: PACKET_VIEWER, render: () => <PacketViewer /> });
  registerCommand({ id: 'network.packetViewer', title: 'Packet Viewer', category: 'Network', run: showPacketViewer });
  registerMenuItem({ menu: 'run', group: '6_network', order: 1, command: 'network.packetViewer' });

  // The emulator's adapter, again whenever the connection changes; and the packets again when the ports change.
  effect(() => { targetStatus(); void refreshStatus(); });
  let ports = '';
  effect(() => {
    const now = JSON.stringify(getSetting(PORTS_SETTING) ?? {});
    if (ports && now !== ports && packets().length) { redissect(); }
    ports = now;
  });
}
