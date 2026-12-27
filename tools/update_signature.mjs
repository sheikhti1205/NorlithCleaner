// Offline Ed25519 signing and verification for stable release manifests.
//
// The private key stays outside the repository and CI. Sign the exact manifest
// bytes that the release workflow generated, then attach the 64-byte signature
// as NorlithCleaner-<version>-win-x64.zip.sig. The app verifies that signature
// against the pinned public key in crates/app/update-signing-public-key.pem.
//
// Node.js 18+ built-ins only; no packages or network access are used.
//
// Usage:
//   node tools/update_signature.mjs sign <manifest> <private-key.pem> <signature-out> [--public-key <pem>]
//   node tools/update_signature.mjs verify <manifest> <signature> [--tag vX.Y.Z] [--public-key <pem>]

import { createPrivateKey, createPublicKey, sign, verify } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const DEFAULT_PUBLIC_KEY = fileURLToPath(
    new URL('../crates/app/update-signing-public-key.pem', import.meta.url),
);
const MAX_MANIFEST_BYTES = 64 * 1024;
const MAX_ARCHIVE_BYTES = 256 * 1024 * 1024;
const EXPECTED_FILES = ['NorlithCleaner.exe', 'LICENSE', 'NOTICE'];

function fail(message) {
    throw new Error(message);
}

function isObject(value) {
    return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function exactKeys(object, expected, context) {
    const keys = Object.keys(object);
    const extra = keys.filter((key) => !expected.includes(key));
    if (extra.length > 0) {
        fail(`The update manifest has an unexpected field '${extra[0]}' in ${context}.`);
    }
}

function sha256Text(value, context) {
    if (typeof value !== 'string' || !/^[0-9a-fA-F]{64}$/.test(value)) {
        fail(`The update manifest entry for ${context} has an invalid SHA-256 digest.`);
    }
    return value.toLowerCase();
}

function parseManifestFile(value, context) {
    if (!isObject(value)) {
        fail(`The update manifest entry for ${context} is not an object.`);
    }
    exactKeys(value, ['name', 'size', 'sha256'], context);
    if (
        typeof value.name !== 'string' ||
        value.name.length === 0 ||
        value.name.includes('/') ||
        value.name.includes('\\') ||
        value.name === '.' ||
        value.name === '..'
    ) {
        fail(`The update manifest entry for ${context} has no valid file name.`);
    }
    if (
        typeof value.size !== 'number' ||
        !Number.isInteger(value.size) ||
        value.size <= 0 ||
        value.size > MAX_ARCHIVE_BYTES
    ) {
        fail(`The update manifest entry for ${context} has no usable size.`);
    }
    return {
        name: value.name,
        size: value.size,
        sha256: sha256Text(value.sha256, context),
    };
}

function validateManifestBytes(bytes) {
    if (bytes.length === 0) {
        fail('The update manifest is empty.');
    }
    if (bytes.length > MAX_MANIFEST_BYTES) {
        fail('The update manifest is too large.');
    }
    let text;
    try {
        text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
    } catch {
        fail('The update manifest is not UTF-8 text.');
    }
    let document;
    try {
        document = JSON.parse(text);
    } catch (error) {
        fail(`The update manifest is not valid JSON: ${error.message}`);
    }
    if (!isObject(document)) {
        fail('The update manifest is not a JSON object.');
    }
    exactKeys(
        document,
        ['product', 'channel', 'version', 'architecture', 'archive', 'files'],
        'the manifest',
    );
    if (typeof document.product !== 'string') {
        fail('The update manifest has no product field.');
    }
    if (document.product !== 'norlith-cleaner') {
        fail(`The update manifest is for product '${document.product}', not Norlith Cleaner.`);
    }
    if (typeof document.channel !== 'string') {
        fail('The update manifest has no channel field.');
    }
    if (document.channel !== 'stable') {
        fail(`The update manifest channel '${document.channel}' is not the stable channel.`);
    }
    if (typeof document.architecture !== 'string') {
        fail('The update manifest has no architecture field.');
    }
    if (document.architecture !== 'x64') {
        fail(`The update manifest architecture '${document.architecture}' is not Windows x64.`);
    }
    if (typeof document.version !== 'string' || !/^\d+\.\d+\.\d+$/.test(document.version)) {
        fail('The update manifest version is not MAJOR.MINOR.PATCH.');
    }
    const version = document.version;
    const expectedArchive = `NorlithCleaner-${version}-win-x64.zip`;
    const archive = parseManifestFile(document.archive, 'the archive');
    if (archive.name !== expectedArchive) {
        fail(
            `The update manifest archive '${archive.name}' does not match ${expectedArchive}.`,
        );
    }
    if (!Array.isArray(document.files) || document.files.length !== EXPECTED_FILES.length) {
        fail(`The update manifest must list exactly ${EXPECTED_FILES.length} archive files.`);
    }
    const files = document.files.map((entry) => parseManifestFile(entry, 'a file entry'));
    const seen = new Set();
    let expanded = 0;
    for (const file of files) {
        if (!EXPECTED_FILES.includes(file.name)) {
            fail(`The update manifest lists unexpected archive file '${file.name}'.`);
        }
        if (seen.has(file.name)) {
            fail(`The update manifest lists '${file.name}' more than once.`);
        }
        seen.add(file.name);
        expanded += file.size;
        if (expanded > MAX_ARCHIVE_BYTES) {
            fail("The update manifest's archive files exceed the allowed expanded size.");
        }
    }
    return { version, archive, files };
}

function loadPublicKey(path) {
    if (!existsSync(path)) {
        fail(`The public key file '${path}' does not exist.`);
    }
    let key;
    try {
        key = createPublicKey({ key: readFileSync(path), format: 'pem' });
    } catch (error) {
        fail(`The public key file '${path}' is not a readable PEM public key: ${error.message}`);
    }
    if (key.asymmetricKeyType !== 'ed25519') {
        fail(`The public key file '${path}' is not an Ed25519 key.`);
    }
    return key;
}

function parseArgs(argv) {
    const positionals = [];
    let publicKey = DEFAULT_PUBLIC_KEY;
    let tag = null;
    for (let index = 0; index < argv.length; index += 1) {
        const arg = argv[index];
        if (arg === '--public-key') {
            if (index + 1 >= argv.length) {
                fail('--public-key needs a path.');
            }
            publicKey = resolve(argv[index + 1]);
            index += 1;
        } else if (arg === '--tag') {
            if (index + 1 >= argv.length) {
                fail('--tag needs a release tag.');
            }
            tag = argv[index + 1];
            index += 1;
        } else if (arg.startsWith('--')) {
            fail(`Unknown option '${arg}'.`);
        } else {
            positionals.push(arg);
        }
    }
    return { positionals, publicKey, tag };
}

function readManifest(path) {
    if (!existsSync(path)) {
        fail(`The manifest file '${path}' does not exist.`);
    }
    const bytes = readFileSync(path);
    const manifest = validateManifestBytes(bytes);
    return { bytes, manifest };
}

function runSign(paths, publicKeyPath) {
    const [manifestPath, privateKeyPath, outputPath] = paths;
    if (!manifestPath || !privateKeyPath || !outputPath) {
        fail('Usage: sign <manifest> <private-key.pem> <signature-out> [--public-key <pem>]');
    }
    const { bytes, manifest } = readManifest(resolve(manifestPath));
    if (!existsSync(privateKeyPath)) {
        fail(`The private key file '${privateKeyPath}' does not exist.`);
    }
    let privateKey;
    try {
        privateKey = createPrivateKey({
            key: readFileSync(resolve(privateKeyPath)),
            format: 'pem',
        });
    } catch (error) {
        fail(`The private key could not be read as PEM: ${error.message}`);
    }
    if (privateKey.asymmetricKeyType !== 'ed25519') {
        fail('The private key is not an Ed25519 key.');
    }
    const signature = sign(null, bytes, privateKey);
    if (signature.length !== 64) {
        fail(`The signer produced ${signature.length} bytes instead of a 64-byte Ed25519 signature.`);
    }
    const publicKey = loadPublicKey(publicKeyPath);
    if (!verify(null, bytes, publicKey, signature)) {
        fail('The produced signature does not match the selected public key. Nothing was written.');
    }
    const destination = resolve(outputPath);
    try {
        writeFileSync(destination, signature, { flag: 'wx' });
    } catch (error) {
        if (error.code === 'EEXIST') {
            fail(`Refusing to overwrite existing signature '${destination}'.`);
        }
        fail(`The signature could not be written to '${destination}': ${error.message}`);
    }
    console.log(
        `Signed update manifest ${basename(manifestPath)} for version ${manifest.version} -> ${destination} ` +
            `(64-byte Ed25519 signature verified against ${publicKeyPath}).`,
    );
}

function runVerify(paths, publicKeyPath, tag) {
    const [manifestPath, signaturePath] = paths;
    if (!manifestPath || !signaturePath) {
        fail('Usage: verify <manifest> <signature> [--tag vX.Y.Z] [--public-key <pem>]');
    }
    const { bytes, manifest } = readManifest(resolve(manifestPath));
    if (tag !== null) {
        const match = /^v(\d+\.\d+\.\d+)$/.exec(tag);
        if (!match) {
            fail(`The expected tag '${tag}' is not a stable vMAJOR.MINOR.PATCH tag.`);
        }
        if (match[1] !== manifest.version) {
            fail(`The manifest version ${manifest.version} does not match tag ${tag}.`);
        }
    }
    if (!existsSync(signaturePath)) {
        fail(`The signature file '${signaturePath}' does not exist.`);
    }
    const signature = readFileSync(resolve(signaturePath));
    if (signature.length !== 64) {
        fail(`The signature is ${signature.length} bytes; an Ed25519 signature must be 64 bytes.`);
    }
    const publicKey = loadPublicKey(publicKeyPath);
    if (!verify(null, bytes, publicKey, signature)) {
        fail('The signature does not verify against the selected public key and manifest bytes.');
    }
    console.log(
        `Verified update manifest ${basename(manifestPath)} for version ${manifest.version} ` +
            `with ${publicKeyPath}.`,
    );
}

function main() {
    const [command, ...rest] = process.argv.slice(2);
    if (!command || command === '--help' || command === '-h') {
        console.log(
            'Usage:\n' +
                '  node tools/update_signature.mjs sign <manifest> <private-key.pem> <signature-out> [--public-key <pem>]\n' +
                '  node tools/update_signature.mjs verify <manifest> <signature> [--tag vX.Y.Z] [--public-key <pem>]',
        );
        return;
    }
    const { positionals, publicKey, tag } = parseArgs(rest);
    if (command === 'sign') {
        if (tag !== null) {
            fail('--tag applies only to verify.');
        }
        runSign(positionals, publicKey);
    } else if (command === 'verify') {
        runVerify(positionals, publicKey, tag);
    } else {
        fail(`Unknown command '${command}'. Use sign or verify.`);
    }
}

try {
    main();
} catch (error) {
    console.error(`error: ${error.message}`);
    process.exitCode = 1;
}
