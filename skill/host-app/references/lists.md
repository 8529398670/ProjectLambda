# Verbs and error codes

Made from the host’s code by its tests. Do not change it by hand.

## Verbs

A page uses the functions of `host`, or `host.send( verb , input )` for a verb that has none.

| Verb | Page | Lambda |
| --- | --- | --- |
| `always.alive` | | Yes |
| `awake.off` | Yes | |
| `awake.on` | Yes | |
| `boxes.close` | Yes | |
| `boxes.list` | Yes | |
| `boxes.make` | Yes | |
| `camera.code` | Yes | |
| `camera.photo` | Yes | |
| `camera.video` | Yes | |
| `channels.close` | Yes | |
| `channels.listen` | | Yes |
| `channels.open` | Yes | |
| `channels.send` | Yes | |
| `docs.access` | Yes | |
| `docs.add_to_list` | Yes | Yes |
| `docs.add_to_number` | Yes | Yes |
| `docs.batch` | Yes | Yes |
| `docs.copies` | Yes | |
| `docs.create` | Yes | Yes |
| `docs.delete` | Yes | Yes |
| `docs.get` | Yes | Yes |
| `docs.give` | Yes | |
| `docs.go_back` | Yes | |
| `docs.leave` | Yes | |
| `docs.list` | Yes | Yes |
| `docs.purge` | Yes | Yes |
| `docs.put_in_group` | Yes | |
| `docs.query` | Yes | Yes |
| `docs.remove` | Yes | Yes |
| `docs.remove_from_list` | Yes | Yes |
| `docs.replace` | Yes | Yes |
| `docs.restore` | Yes | Yes |
| `docs.set` | Yes | Yes |
| `docs.share` | Yes | Yes |
| `docs.trash` | Yes | Yes |
| `docs.watch` | | Yes |
| `entries.add` | Yes | |
| `entries.delete` | Yes | |
| `entries.list` | Yes | |
| `files.delete` | Yes | Yes |
| `files.details` | | Yes |
| `files.get` | Yes | |
| `files.list` | Yes | Yes |
| `files.purge` | Yes | Yes |
| `files.put` | Yes | |
| `files.read` | | Yes |
| `files.rename` | Yes | Yes |
| `files.restore` | Yes | Yes |
| `files.start` | | Yes |
| `files.trash` | Yes | Yes |
| `groups.change` | Yes | |
| `groups.create` | Yes | |
| `groups.delete` | Yes | |
| `groups.leave` | Yes | |
| `groups.list` | Yes | |
| `groups.members` | Yes | |
| `groups.rename` | Yes | |
| `host.describe` | Yes | Yes |
| `lambdas.call` | Yes | Yes |
| `lambdas.cancel` | Yes | Yes |
| `lambdas.describe` | | Yes |
| `lambdas.follow` | Yes | |
| `lambdas.jobs` | Yes | Yes |
| `lambdas.log` | Yes | Yes |
| `lambdas.result` | Yes | Yes |
| `lambdas.start` | Yes | Yes |
| `lambdas.status` | Yes | Yes |
| `links.list` | Yes | |
| `links.make` | Yes | |
| `links.stop` | Yes | |
| `locks.release` | | Yes |
| `locks.renew` | | Yes |
| `locks.take` | | Yes |
| `logs.write` | Yes | Yes |
| `notices.send` | Yes | Yes |
| `page.announce` | Yes | |
| `page.ask` | Yes | |
| `page.ask_access` | Yes | |
| `page.ask_text` | Yes | |
| `page.back` | Yes | |
| `page.bar` | Yes | |
| `page.copies` | Yes | |
| `page.forward` | Yes | |
| `page.go` | Yes | |
| `page.groups` | Yes | |
| `page.history` | Yes | |
| `page.listen` | Yes | |
| `page.redo` | Yes | |
| `page.report` | Yes | |
| `page.save_file` | Yes | |
| `page.say` | Yes | |
| `page.share` | Yes | |
| `page.shortcuts` | Yes | |
| `page.step` | Yes | |
| `page.undo` | Yes | |
| `page.waiting` | Yes | |
| `people.find` | Yes | Yes |
| `people.me` | Yes | Yes |
| `place.follow` | Yes | |
| `place.once` | Yes | |
| `run.cancelled` | | Yes |
| `run.outside` | | Yes |
| `run.progress` | | Yes |
| `run.save` | | Yes |
| `run.send` | | Yes |
| `schedules.delete` | Yes | Yes |
| `schedules.list` | Yes | Yes |
| `schedules.pause` | Yes | Yes |
| `schedules.resume` | Yes | Yes |
| `schedules.run` | Yes | |
| `schedules.save` | Yes | Yes |
| `screen.full` | Yes | |
| `screen.part` | Yes | |
| `secrets.get` | | Yes |
| `services.connect` | Yes | |
| `services.disconnect` | Yes | |
| `services.key` | | Yes |
| `services.list` | Yes | Yes |
| `services.token` | | Yes |
| `sites.begin` | | Yes |
| `sites.cancel` | | Yes |
| `sites.finish` | | Yes |
| `sites.forget` | | Yes |
| `sites.list` | | Yes |
| `sites.put` | | Yes |
| `sites.redirect` | | Yes |
| `sites.remove` | | Yes |
| `sound.record` | Yes | |

## Error codes

A lambda can give codes of its own besides these. `offline` means that there was no answer at all, and `unreachable` that it did not come from the host.

| Code | Status | Message |
| --- | --- | --- |
| `add_only` | 403 | You can only add something here. |
| `already_saved` | 409 | This change was saved before. |
| `bad_code` | 400 | That code does not work. |
| `bad_csrf` | 403 | The page is out of date. Load it again. |
| `bad_file` | 400 |  |
| `bad_input` | 400 |  |
| `bad_lambda_answer` | 500 | The lambda gave an answer that the host cannot read. |
| `bad_list` | 400 |  |
| `bad_password` | 400 | That name does not go with that password or PIN. |
| `bad_request` | 400 |  |
| `bad_signature` | 403 | The signature does not hold. |
| `cancelled` | 500 | The job was cancelled. |
| `cannot_tell` | 409 | This change can have been saved before. |
| `cannot_undo` | 409 | This cannot be taken back. |
| `changed` | 412 | Something of this was changed since. |
| `closed_now` | 503 | The host is closed for maintenance. It opens again by itself. |
| `collection_full` | 507 | There is no room left in this collection. |
| `connection_ended` | 401 | The sealed connection has ended. |
| `end_to_end` | 409 | The host cannot open these docs. |
| `gone_for_good` | 410 | This was deleted for good. |
| `home_unknown` | 503 | The host does not know its public address yet. Try again soon. |
| `host_failed` | 500 | Something went wrong in the host. |
| `host_restarted` | 500 | The host stopped several times while this job ran, so it was given up. |
| `id_taken` | 409 | There is already a doc with this ID. |
| `in_use` | 409 | The camera or the microphone cannot be used right now. |
| `is_moving` | 409 | This is being moved already. |
| `key_ended` | 401 | This API key does not work, or it has ended. |
| `key_expired` | 401 | The key has ended. |
| `key_not_allowed` | 403 |  |
| `keys_lost` | 500 | Private jobs cannot go on after the host was restarted. Start it again. |
| `lambda_failed` | 500 | Something went wrong in the lambda. |
| `last_manager` | 409 | Somebody has to be left who manages this. Give that right to someone first. |
| `lock_lost` | 409 | Another call can have taken the lock since. |
| `lock_taken` | 409 | Another call has the lock. |
| `mirrored` | 403 | This doc follows the one of somebody else. Make a copy of it to change that. |
| `mirrors_off` | 403 | The owner has to switch on copies between instances for both people. |
| `mode_not_allowed` | 403 | The owner did not allow the host to read this collection. |
| `moving` | 503 | This is being moved to another place. Try again in a moment. |
| `needs_account` | 400 | This key is for several accounts, so say which. |
| `needs_connect` | 403 |  |
| `needs_group` | 400 |  |
| `needs_index` | 400 | The collection is too large to look through without an index of …. |
| `needs_press` | 403 | This works only right after the person pressed something. |
| `no_device` | 404 | There is no camera or microphone for this. |
| `no_file` | 404 | There is no such file. |
| `no_job` | 404 | There is no such job. |
| `no_key` | 403 | This lambda was not given that doc. |
| `no_place` | 409 | The browser does not know where it is right now. |
| `no_room_for_nested` | 503 | The lambdas that call one another need too much memory together. |
| `no_sandbox` | 503 | Lambdas cannot run at the moment. |
| `no_second` | 403 | First set up codes or a passkey. |
| `no_secret` | 404 | The instance has no secret …. |
| `not_a_publisher` | 403 | This lambda cannot publish to that site from here. |
| `not_allowed` | 403 |  |
| `not_found` | 404 |  |
| `not_kept` | 410 | What was there then is not kept any more. |
| `not_listed` | 403 | This page or lambda does not list …. |
| `not_possible` | 409 |  |
| `not_post` | 405 | This address takes only POST. |
| `not_sealed` | 403 | This has to come through a sealed connection. |
| `not_set_up` | 503 | This host is not set up yet. |
| `not_signed_in` | 401 | You are not signed in. |
| `not_supported` | 400 |  |
| `not_sure` | 409 |  |
| `nothing_to_undo` | 409 | There is nothing to take back or to do again. |
| `only_lambdas` | 403 | Only the lambdas that … lists can change something there. |
| `other_request` | 422 | The idempotency key was used for another request. |
| `out_of_memory` | 500 | The lambda needed more memory than it can have. |
| `out_of_space` | 507 | The host has no room left to save this. |
| `pick_not_allowed` | 403 |  |
| `place_ended` | 401 | Your time in this instance is over. Ask an admin. |
| `read_only` | 403 | You can only read here. |
| `read_only_now` | 503 | The host is being worked on. You can read everything, and change things once it is done. |
| `refused` | 403 | The person does not want this. |
| `result_gone` | 410 | The result of this job is not kept any more. |
| `role_too_low` | 403 | Your role is not high enough for this. |
| `sandbox_ended` | 500 | The sandbox of the lambda ended before it was done. |
| `second_needed` | 401 | This needs a code or a passkey too. |
| `secret_not_allowed` | 403 | This lambda may not open the secret …. |
| `service_failed` | 502 |  |
| `shortcut_taken` | 409 |  |
| `still_running` | 409 | The first request with this key still runs. |
| `stopped` | 400 | The page stopped sending this file. |
| `storage_full` | 507 | There is no room left for your files. |
| `timed_out` | 500 | It took too long. |
| `too_big` | 413 | That is larger than the host takes. |
| `too_busy` | 429 | Too much is running at the moment. Try again soon. |
| `too_deep` | 409 | At most … lambdas can call one another in a row. |
| `too_many_requests` | 429 | Too many requests. Wait a moment. |
| `unknown_verb` | 404 | The host has no such verb. |
| `update_running` | 409 | Another update of this site is not finished yet. |
| `update_waits` | 409 | An update that waits for its time changes the same. Name it in replace. |
| `updating` | 503 | The host is being updated. Try again in a moment. |
| `wrong_origin` | 403 | The request came from another site. |
