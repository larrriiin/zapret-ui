function assertBotDraft(release, tag) {
  if (release.tag_name !== tag || !release.draft || !release.prerelease ||
      release.author?.login !== 'github-actions[bot]') {
    throw new Error('Refusing to overwrite an existing release for ' + tag);
  }
}

module.exports = async function resolveRelease({ github, context, tag, version }) {
  if (tag !== 'v' + version) throw new Error('Release tag must match the checked-out version.');
  const repos = github.rest.repos;
  const repo = context.repo;
  // The tag endpoint can omit drafts. Authenticated listing includes them.
  for await (const page of github.paginate.iterator(repos.listReleases, { ...repo, per_page: 100 })) {
    const existing = page.data.find(r => r.tag_name === tag);
    if (!existing) continue;
    assertBotDraft(existing, tag);
    return existing.id;
  }

  let previous;
  try {
    previous = (await repos.getLatestRelease(repo)).data.tag_name;
  } catch (error) {
    if (error.status !== 404) throw error;
  }
  const { data: notes } = await repos.generateReleaseNotes({
    ...repo, tag_name: tag, previous_tag_name: previous,
  });
  let body = notes.body || '';
  if (previous) {
    const compare = context.serverUrl + '/' + repo.owner + '/' + repo.repo + '/compare/' + previous + '...' + tag;
    if (!body.includes(compare)) body = (body + '\n\n**Full Changelog**: ' + compare).trim();
  }
  const { data } = await repos.createRelease({
    ...repo, tag_name: tag, name: 'ZAPRET UI ' + tag, body,
    draft: true, prerelease: true, make_latest: 'false',
  });
  return data.id;
};

// Use the same ID as the scan step. Tag lookup may not find an unpublished draft.
module.exports.publishDraft = async function publishDraft({ github, context, tag, releaseId }) {
  const target = { ...context.repo, release_id: releaseId };
  const repos = github.rest.repos;
  const { data: release } = await repos.getRelease(target);
  assertBotDraft(release, tag);
  await repos.updateRelease({ ...target, draft: false, prerelease: true, make_latest: 'false' });
};
