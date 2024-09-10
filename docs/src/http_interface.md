# HTTP Interface

Lorry has a web interface as well as a REST API for configuration and management.

Once Lorry has been launched by default it will be available at 
[http://localhost:3000](http://localhost:3000).

## Web Interface 

![Lorry Logo](images/screenshot.png)

The main page will list mirror status of each job and there is also a debug
page which can display which active jobs are running on which thread. The 
config page will show each currently configured Lorry.

## Endpoints

The following endpoints are available for users to interact with the controller.

### Health Check

`GET /1.0/health-check`

### List Jobs

`GET /1.0/list-jobs`

Lists of all the jobs that have been given to workers.

Example output:

```json
[
  {
    "id": 1,
    "path": "lorry-mirrors/github/octocat/hello-world",
    "exit_status": {
      "Finished": {
        "exit_code": 0,
        "disk_usage": 311296
      }
    },
    "host": "worker-0"
  }
]
```

### List Lorries

`GET /1.0/list-lorries`

Lists all the lorries configured on the controller.

Example Output:

```json
[
  {
    "path": "lorry-mirrors/github/octocat/hello-world",
    "name": "lorry-mirrors/github/octocat/hello-world",
    "spec": {
      "type": "git",
      "url": "https://github.com/octocat/Hello-World.git",
      "check-certificates": true,
      "refspecs": null
    },
    "running_job": null,
    "last_run": 1696523383,
    "interval": "PT60S",
    "lorry_timeout": "PT60S",
    "last_run_results": {
      "Finished": {
        "exit_code": 0,
        "disk_usage": 311296
      }
    },
    "last_run_output": "...",
    "purge_before": 1696512967
  }
]
```

### Metrics

`GET /1.0/metrics`

Returns information of jobs and lorries exported as metrics for 
[Prometheus](https://prometheus.io):

- Total jobs number: how many mirroring jobs have been run from starting of lorry, this can only go up
  - successful jobs number: how many mirroring jobs have been successfully run from starting of lorry, this can only go up
  - failed jobs number: how many mirroring jobs have been failed from starting of lorry, this can only go up

- Total lorries number: how many mirroring jobs are running right now, this can go up and down
  - successful lorries number: how many mirroring jobs are succeeding right now, this can go up and down
  - failed lorries number: how many mirroring jobs are failing right now, this can go up and down

Example Output:

```text
# HELP lorry2_total_jobs The total amount of jobs.
# TYPE lorry2_total_jobs gauge
lorry2_total_jobs 404596
# HELP lorry2_total_lorries The total amount of lorries.
# TYPE lorry2_total_lorries gauge
lorry2_total_lorries 523
# HELP lorry2_total_jobs_errors The total amount of failed jobs.
# TYPE lorry2_total_jobs_errors gauge
lorry2_total_jobs_errors 36100
# HELP lorry2_total_lorries_errors The total amount of lorries in a failed state.
# TYPE lorry2_total_lorries_errors gauge
lorry2_total_lorries_errors 9
# HELP lorry2_successful_lorries The total amount of successful mirrors.
# TYPE lorry2_successful_lorries gauge
lorry2_successful_lorries 514
# HELP lorry2_successful_jobs The total amount of successful jobs.
# TYPE lorry2_successful_jobs gauge
lorry2_successful_jobs 368494
# EOF
```
