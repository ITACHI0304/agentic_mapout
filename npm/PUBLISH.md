# Publish Mapout to npm

The GitHub repository can stay private. A public npm release makes the five native executables, launcher, license and package README available to everyone. Check that you intend to distribute these files publicly. GitHub Packages and the public npm registry use different addresses.

## 1. Build the release

Start at the repository root on the commit you want to release. Use a fresh version in `Cargo.toml` and `Cargo.lock` for every npm release. The first example uses 0.1.0. Make sure CI is green before creating a tag. Tagging runs the GitHub release workflow and creates a GitHub release. It does not publish to npm.

```sh
git tag v0.1.0
git push origin v0.1.0
```

Wait for the release workflow to finish. The five individual npm archives are private previews with the same name and version. The next step combines their binaries into one package. This makes a single publish possible and increases download size. Setup copies just the matching executable to the project.

## 2. Prepare and inspect the package

On macOS or Linux use GitHub CLI with repository access, Node 18+, npm and tar. Run these commands from the same checkout as the tag. Sign in yourself with the npm account that will own the package, with two-factor authentication enabled. Do not paste passwords, one-time codes or tokens into chat.

```sh
npm login --registry=https://registry.npmjs.org
owner=$(npm whoami --registry=https://registry.npmjs.org)
assets=$(mktemp -d)
gh release download v0.1.0 --dir "$assets" --pattern 'mapout-*.tgz*'
stage=$(node npm/registry.mjs "$owner" "$assets")
echo "$stage"
```

Stop if any command fails. The staging script checks each asset against its release checksum, platform and version. It writes to a fresh directory under `target/`. Checksums detect corruption. Use assets from your own trusted release. Inspect the staged package and its file list before continuing.

```sh
cd "$stage"
cat package.json
npm pack --dry-run
npm publish --dry-run --access public --registry=https://registry.npmjs.org
```

Expect the name `@YOUR_NPM_USERNAME/mapout`, five executables, one launcher, README, license and package metadata. Never publish from the repository root. The package has no lifecycle scripts or runtime package dependencies.

## 3. Publish and verify

The next command makes this version public. Complete npm's authentication prompt. npm permanently reserves each published name and version combination.

```sh
npm publish --access public --registry=https://registry.npmjs.org
npm view "@$owner/mapout" version --registry=https://registry.npmjs.org
```

Once the version is visible, users can run `npx -y @YOUR_NPM_USERNAME/mapout setup` from a trusted project. Replace the placeholder with the actual npm username. They do not need your GitHub access or an npm account for a public package.

See npm’s [scoped public package guide](https://docs.npmjs.com/creating-and-publishing-scoped-public-packages/) and [publish command reference](https://docs.npmjs.com/cli/v11/commands/npm-publish/).
