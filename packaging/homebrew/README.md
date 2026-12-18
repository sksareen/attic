# Homebrew tap for Attic

`brew install sksareen/tap/attic` needs a tap repo named `sksareen/homebrew-tap`.

1. Create the empty public repo `sksareen/homebrew-tap` on GitHub and clone it.
2. Tag and push a release in the attic repo (`git tag v0.1.0 && git push origin v0.1.0`)
   and wait for the Release workflow to publish the tarballs.
3. Generate the formula from the attic repo:

   ```sh
   packaging/homebrew/update-formula.sh 0.1.0 /path/to/homebrew-tap/Formula/attic.rb
   ```

   This reads each release `.sha256` file and fills in the version and checksums.
   Leave `packaging/homebrew/attic.rb` as the template (omit the output path only if
   you want to overwrite it; `git checkout` restores it).
4. Commit and push the tap:

   ```sh
   cd /path/to/homebrew-tap && git add Formula/attic.rb && git commit -m "attic 0.1.0" && git push
   ```
5. Check it: `brew install sksareen/tap/attic && attic --help`.

For each later release, repeat steps 2-4.
