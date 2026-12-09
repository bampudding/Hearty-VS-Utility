import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
} from 'vscode-languageclient/node';

let client: LanguageClient | undefined;

function resolveServerPath(context: vscode.ExtensionContext): string {
  const configured = vscode.workspace
    .getConfiguration('heartyVsUtility')
    .get<string>('serverPath')
    ?.trim();
  if (configured) {
    return configured;
  }

  const binaryName =
    process.platform === 'win32'
      ? 'hearty-vs-utility-server.exe'
      : 'hearty-vs-utility-server';

  const candidates = [
    path.join(context.extensionPath, 'bin', binaryName),
    path.join(context.extensionPath, 'server', 'target', 'release', binaryName),
    path.join(context.extensionPath, 'server', 'target', 'debug', binaryName),
  ];

  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }

  return binaryName;
}

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  const command = resolveServerPath(context);

  const serverOptions: ServerOptions = {
    run: { command },
    debug: { command },
  };

  const clientOptions: LanguageClientOptions = {
    documentSelector: [
      { scheme: 'file', language: 'typescriptreact' },
      { scheme: 'file', language: 'javascriptreact' },
      { scheme: 'file', language: 'scss' },
      { scheme: 'file', language: 'css' },
    ],
    synchronize: {
      fileEvents: [
        vscode.workspace.createFileSystemWatcher('**/*.{scss,sass,css}'),
      ],
    },
  };

  client = new LanguageClient(
    'heartyVsUtility',
    'Hearty VS Utility',
    serverOptions,
    clientOptions,
  );

  await client.start();
}

export async function deactivate(): Promise<void> {
  if (client) {
    const active = client;
    client = undefined;
    await active.stop();
  }
}
