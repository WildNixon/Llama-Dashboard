# Using the card from a program

How a program asks for the card, uses it and gives it back. The two examples below are complete. The full list of paths and rules is the [contract](../API.md); this page only shows the way through.

You need a project file with the profile your program wants. See [Projects](projects.md). The examples use the project `novel-foundry`, its profile `foundry-e2b` and the role `writer`.

## The five steps

| Step | Request | What it is for |
|---|---|---|
| 1. Ask | `POST /api/lease` | You get a lease with an `id`, at once. It is not ready yet |
| 2. Wait | `GET /api/lease?id=...` | Look every few seconds until `status` is `active`. Only then are the models loaded and tested |
| 3. Call | `POST /gw/<project>/v1/chat/completions` | The same calls as llama-server's own `/v1/` paths. `model` may be a role, such as `writer` |
| 4. Renew | `POST /api/lease/renew` | Says that you are still there. Needed only when you make no call for a long time |
| 5. Release | `POST /api/lease/release` | Gives the card back. Do this also when your program fails |

Three rules:

- Every `POST` to `/api/` needs the header `X-Llama-Dash: 1`. Without it the answer is 403. Calls to `/gw/` do not need it.
- An action that fails usually answers with status 200 and `"ok": false`. So look at `ok`, not only at the status. `error` says why.
- Only programs on this PC can use the dashboard. The address is `http://127.0.0.1:8780`.

## How long a lease lasts

`ttl_s` is how many seconds the lease lives without a sign of life. The default is 600, and 86400 is the most. Every call keeps it alive, also a call that takes an hour. So renew only when your program does something else for a long time.

When the time is up the lease is `expired`, and the next project gets the card.

A request that still waits in the queue does not expire. If your program stops while it waits, release the lease, or it keeps its place. Both examples do that.

## What status means

| `status` | What it means | What your program does |
|---|---|---|
| `queued` | another project has the card, or is before you | wait. `place` is your place in the queue |
| `needs_allow` | the user must press **Allow** on the page | wait. It can take hours, so do not give up after a minute |
| `preparing` | the models are being loaded and tested | wait |
| `active` | the card is yours | start |
| `refused` | the user pressed **Deny**, or something is in the way | stop. `message` says why |
| `failed` | the setup went wrong, the server crashed, or the user took the card back | stop, or ask for a new lease. `message` says why |
| `expired` | no call and no renewal for `ttl_s` seconds | ask for a new lease |
| `released` | you gave the card back, or the user pressed **Release** | done |

`needs_allow` is left out when the project's file has `allow_unattended = true`, unless the user pressed **Stop server** while you waited.

Asking again for the profile you already have gives you the same lease. So a program that was restarted can simply ask again.

To get an answer at once instead of a place in the queue, send `"wait": false`. If the card is taken, the status is `refused` and `message` names who has it.

## What 409 means

A 409 from `/gw/` means that the card is not yours now. The call did not reach a model.

- `Project novel-foundry holds no lease. ...`: you did not ask, you still wait in the queue or for **Allow**, or your lease is over. Look at the lease: its `status` and `message` say which.
- `Project novel-foundry's lease is not ready yet. ...`: the models are still being loaded. Wait until `status` is `active`.

Do not send the call again in a loop. Go back to step 1 or 2.

A 409 with `"needs_confirm": true` comes from the paths that the buttons of the page use, such as `/api/server/stop`. It means that the action would disturb a project that has the card. A program that only leases and calls never sees it.

A 502 from `/gw/` means that llama-server did not answer. The dashboard never sends a call twice, because that could write the same text twice. Your program decides whether to ask again.

## Python

Needs only Python itself, no packages. Save it as **use_card.py** and run `python use_card.py`.

```python
import json
import time
import urllib.error
import urllib.request

DASHBOARD = "http://127.0.0.1:8780"
PROJECT = "novel-foundry"
PROFILE = "foundry-e2b"

# The dashboard is on this PC, so no proxy.
web = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def send(path, body=None, timeout=60):
    """One request. Gives back the answer, or stops with the reason."""
    request = urllib.request.Request(DASHBOARD + path)
    if body is not None:
        request.data = json.dumps(body).encode("utf-8")
        request.add_header("Content-Type", "application/json")
        request.add_header("X-Llama-Dash", "1")
    try:
        with web.open(request, timeout=timeout) as reply:
            answer = json.load(reply)
    except urllib.error.HTTPError as e:
        raise RuntimeError(f"{path} answered {e.code}: {e.read().decode('utf-8', 'replace')}")
    if answer.get("ok") is False:
        raise RuntimeError(answer["error"])
    return answer


def get_card():
    """Asks for the card and waits until the models are ready. Gives back the lease's id."""
    lease = send("/api/lease", {"project": PROJECT, "profile": PROFILE, "ttl_s": 600})["lease"]
    shown = None
    try:
        while lease["status"] in ("queued", "needs_allow", "preparing"):
            if lease["status"] != shown:
                shown = lease["status"]
                print(shown, lease["message"])
            time.sleep(2)
            lease = send("/api/lease?id=" + lease["id"])["lease"]
    except BaseException:
        release(lease["id"])  # also after Ctrl+C: give up the place in the queue
        raise
    if lease["status"] != "active":
        raise RuntimeError(f"No card: {lease['status']}. {lease['message']}")
    print("active", lease["message"])
    return lease["id"]


def renew(lease_id):
    """Says that we are still here. Stops with the reason when the lease is over."""
    send("/api/lease/renew", {"id": lease_id})


def release(lease_id):
    send("/api/lease/release", {"id": lease_id})


def write(prompt):
    answer = send(
        f"/gw/{PROJECT}/v1/chat/completions",
        {
            "model": "writer",  # a role from the project's file
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": 200,
        },
        timeout=3600,
    )
    return answer["choices"][0]["message"]["content"]


lease_id = get_card()
try:
    for prompt in ["Describe a harbour at night.", "Describe the same harbour at noon."]:
        renew(lease_id)  # finds out early when the card was taken away
        print(write(prompt))
finally:
    release(lease_id)
print("released")
```

## PowerShell

The same steps. Save it as **use_card.ps1** and run `powershell -ExecutionPolicy Bypass -File use_card.ps1`.

```powershell
$ErrorActionPreference = "Stop"
$dashboard = "http://127.0.0.1:8780"
$project = "novel-foundry"
$profileName = "foundry-e2b"

# One POST. Gives back the answer, or stops with the reason.
function Send-Request($path, $body) {
  $answer = Invoke-RestMethod -Method Post -Uri "$dashboard$path" -TimeoutSec 3600 `
    -Headers @{ "X-Llama-Dash" = "1" } -ContentType "application/json; charset=utf-8" `
    -Body ($body | ConvertTo-Json -Depth 5)
  if ($answer.ok -eq $false) { throw $answer.error }
  return $answer
}

$lease = (Send-Request "/api/lease" @{ project = $project; profile = $profileName; ttl_s = 600 }).lease
try {
  while (@("queued", "needs_allow", "preparing") -contains $lease.status) {
    Write-Host $lease.status $lease.message
    Start-Sleep -Seconds 2
    $lease = (Invoke-RestMethod -Uri "$dashboard/api/lease?id=$($lease.id)").lease
  }
  if ($lease.status -ne "active") { throw "No card: $($lease.status). $($lease.message)" }

  foreach ($prompt in @("Describe a harbour at night.", "Describe the same harbour at noon.")) {
    Send-Request "/api/lease/renew" @{ id = $lease.id } | Out-Null
    $reply = Send-Request "/gw/$project/v1/chat/completions" @{
      model = "writer"
      messages = @(@{ role = "user"; content = $prompt })
      max_tokens = 200
    }
    Write-Host $reply.choices[0].message.content
  }
}
finally {
  Send-Request "/api/lease/release" @{ id = $lease.id } | Out-Null
}
Write-Host "released"
```

## A program that cannot do all this

A program that only knows an address for an OpenAI-style server can still use the gateway. Give it `http://127.0.0.1:8780/gw/<project>/v1` as its address, and let a small script like the ones above get the card first and release it at the end. Its calls keep the lease alive.

Calls straight to llama-server on port 8080 still work and are still counted. The gateway adds two things: it records which project made the call, and it refuses a call from a project that does not have the card.
