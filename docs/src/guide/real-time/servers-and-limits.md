# Several servers and limits

What changes when one server becomes several, and the limits every live connection runs under.

## Several servers

On Postgres, run as many copies of the server as you like behind a load balancer that passes WebSockets through: any of them can resume any client, and each reads every commit from the database. To share channels between them, take commits from NATS rather than each reading the database, run sockets apart from pages and jobs, or re-run queries on read replicas, see [live apps from one server to many](../16-security-and-scale.md#live-apps-from-one-server-to-many).

## Limits

| Limit                               | Default                        | What happens                                                 |
| ----------------------------------- | ------------------------------ | ------------------------------------------------------------ |
| Queries per connection              | 256                            | The subscription is refused                                  |
| Streams per connection              | 64                             | The stream ends as failed                                    |
| Channels per connection             | 64                             | The join is refused                                          |
| Running actions and pending results | 16                             | The action is refused with `429`                             |
| One channel's join arguments        | 4 KiB                          | The join is refused                                          |
| One member's presence               | 16 KiB                         | The join is refused                                          |
| One result                          | 512 KiB                        | The subscription fails with a message pointing at pagination |
| One page                            | 1,000 rows                     | The page holds the first 1,000, and says more follow         |
| One frame                           | 1 MiB                          | The frame is refused                                         |
| Frames                              | 256 a second, in bursts of 512 | The connection closes                                        |

Query changes that arrive while a session is busy are combined into one pending batch of current values or errors. Outbound frames have a separate bounded queue. Stream producers wait for capacity, and completed actions keep their admission slots until the session handles their results. These limits bound queued work per connection; application-owned values and the number of connections still affect total memory. A client that stops reading altogether is disconnected after 30 seconds (`Live::stall_timeout`), and its client reconnects and resumes.
