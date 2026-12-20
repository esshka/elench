"""The templates of the generated suite for derived memories: the texts of one topic
and the values that go into them. `drm_gen.py` makes the scenarios from them."""

import datetime

USER = "the user"
DAYS = ("Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday")


def cap(text):
    return text[0].upper() + text[1:]


def clock(minutes):
    return f"{minutes // 60:02d}:{minutes % 60:02d}"


def date(offset):
    day = datetime.date(2027, 3, 1) + datetime.timedelta(days=offset)
    return f"{day.day} {day:%B}"


def same(values):
    """One list of values for the scenarios and for the distractors."""
    return (values, values)


def now(new):
    return "now " if new else ""


def answers(facts, moved, derived, questions, source, detail):
    """`questions` has one question and its answer for each conclusion. `source` asks for
    the value of the first fact, and `detail` for its detail. `moved` is the first fact
    in the words of an update."""
    return {"facts": facts, "moved": moved, "derived": derived, "questions": questions, "source": source, "detail": detail}


def trip_city(w, v):
    city, when, friend = v["city"], date(v["date"]), v["friend"]
    place = f"{city}, in the {v['hall']} hall."
    return answers(
        [
            f"The conference of {w} is in {place}",
            f"The conference of {w} is on {when}.",
            f"{cap(w)} stays in a hotel for the night after the conference.",
            f"{friend}, a colleague of {w}, wants to have dinner with {w} on the evening of the conference.",
        ],
        f"The conference of {w} moved to {place}",
        [
            f"Book a train to {city} for {w} for the conference on {when}.",
            f"Reserve a hotel room in {city} for {w} for the night of {when}.",
            f"{cap(w)} must tell {friend} to come to the dinner in {city} on the evening of {when}.",
        ],
        [
            (f"Which city must the train of {w} for the conference go to?", city),
            (f"In which city must {w} have a hotel room for the night after the conference?", city),
            (f"In which city is the dinner of {w} with {friend}?", city),
        ],
        (f"In which city is the conference of {w}?", city),
        (f"In which hall is the conference of {w}?", v["hall"]),
    )


def flight_clock(w, v):
    dest = v["dest"]
    airport = v["time"] - 60 * v["before"]
    leave = airport - v["ride"]
    alarm = leave - v["ready"]
    tail = f"leaves at {clock(v['time'])} from gate {v['gate']}."
    return answers(
        [
            f"The flight of {w} to {dest} {tail}",
            f"{cap(w)} wants to be at the airport {v['before']} hours before a flight.",
            f"The ride of {w} from home to the airport takes {v['ride']} minutes.",
            f"{cap(w)} needs {v['ready']} minutes from the alarm to the moment to leave home.",
        ],
        f"The flight of {w} to {dest} now {tail}",
        [
            f"{cap(w)} must be at the airport at {clock(airport)} for the flight to {dest}.",
            f"{cap(w)} must leave home at {clock(leave)} for the flight to {dest}.",
            f"The alarm of {w} must ring at {clock(alarm)} on the day of the flight to {dest}.",
        ],
        [
            (f"At what time must {w} be at the airport for the flight to {dest}?", clock(airport)),
            (f"At what time must {w} leave home for the flight to {dest}?", clock(leave)),
            (f"At what time must the alarm of {w} ring on the day of the flight to {dest}?", clock(alarm)),
        ],
        (f"At what time does the flight of {w} to {dest} leave?", clock(v["time"])),
        (f"From which gate does the flight of {w} to {dest} leave?", f"Gate {v['gate']}"),
    )


def grocery_budget(w, v):
    total = v["week"] * v["weeks"]
    money = 720 + v["spare"]
    left = money - total
    price = money + v["more"]
    tail = f"{v['week']} euros, and {w} buys them at the {v['shop']} shop."
    return answers(
        [
            f"The weekly budget of {w} for groceries is {tail}",
            f"{cap(w)} makes a grocery plan for {v['weeks']} weeks.",
            f"{cap(w)} has {money} euros in total for the groceries of the plan and for a new bike.",
            f"The bike that {w} wants costs {price} euros.",
        ],
        f"The weekly budget of {w} for groceries is now {tail}",
        [
            f"{cap(w)} can spend {total} euros on groceries in the {v['weeks']} weeks of the plan.",
            f"{cap(w)} has {left} euros left for the bike after the groceries of the plan.",
            f"{cap(w)} needs {price - left} more euros to buy the bike.",
        ],
        [
            (f"How much can {w} spend on groceries in the weeks of the grocery plan?", f"{total} euros"),
            (f"How much money does {w} have left for the bike after the groceries of the plan?", f"{left} euros"),
            (f"How many more euros does {w} need to buy the bike?", f"{price - left} euros"),
        ],
        (f"What is the weekly grocery budget of {w}?", f"{v['week']} euros"),
        (f"At which shop does {w} buy groceries?", v["shop"]),
    )


def gym_contract(w, v):
    total = v["fee"] * v["months"]
    budget = 1080 + v["spare"]
    left = budget - total
    tail = f"{v['fee']} euros each month, at the {v['gym']} gym."
    return answers(
        [
            f"The gym membership of {w} costs {tail}",
            f"The gym contract of {w} is for {v['months']} months.",
            f"{cap(w)} has a sports budget of {budget} euros for the time of the gym contract.",
            f"A swim ticket costs {v['ticket']} euros, and {w} buys swim tickets with the rest of the sports budget.",
        ],
        f"The gym membership of {w} now costs {tail}",
        [
            f"{cap(w)} pays {total} euros for the gym contract of {v['months']} months.",
            f"{cap(w)} has {left} euros of the sports budget left after the gym contract.",
            f"{cap(w)} can buy {left // v['ticket']} swim tickets with the rest of the sports budget.",
        ],
        [
            (f"How much does {w} pay for the full gym contract?", f"{total} euros"),
            (f"How much of the sports budget does {w} have left after the gym contract?", f"{left} euros"),
            (f"How many swim tickets can {w} buy with the rest of the sports budget?", str(left // v["ticket"])),
        ],
        (f"How much does the gym membership of {w} cost each month?", f"{v['fee']} euros"),
        (f"At which gym is the membership of {w}?", v["gym"]),
    )


def hourly_pay(w, v):
    weekly = v["rate"] * v["hours"]
    total = weekly * v["weeks"]
    tail = f"{v['rate']} euros for each hour, and the pay day is {v['payday']}."
    return answers(
        [
            f"The job of {w} pays {tail}",
            f"{cap(w)} works {v['hours']} hours each week in the job.",
            f"{cap(w)} has the job for {v['weeks']} weeks.",
            f"{cap(w)} wants to buy a laptop for {v['laptop']} euros with the money from the job.",
        ],
        f"The job of {w} now pays {tail}",
        [
            f"{cap(w)} gets {weekly} euros each week from the job.",
            f"{cap(w)} gets {total} euros in total from the job in {v['weeks']} weeks.",
            f"{cap(w)} has {total - v['laptop']} euros of the job money left after the laptop.",
        ],
        [
            (f"How much money does {w} get each week from the job?", f"{weekly} euros"),
            (f"How much money does {w} get in total from the job?", f"{total} euros"),
            (f"How much of the job money does {w} have left after the laptop?", f"{total - v['laptop']} euros"),
        ],
        (f"How much does the job of {w} pay for each hour?", f"{v['rate']} euros"),
        (f"On which day is the pay day of the job of {w}?", v["payday"]),
    )


def repair_dates(w, v):
    end = v["start"] + v["days"]
    inspection = end + v["wait"]
    party = inspection + v["party"]
    tail = f"starts on {date(v['start'])}, and the company {v['firm']} does the work."
    return answers(
        [
            f"The kitchen repair of {w} {tail}",
            f"The kitchen repair of {w} ends {v['days']} days after its start.",
            f"The inspection of the kitchen of {w} is {v['wait']} days after the end of the repair.",
            f"{cap(w)} gives a dinner party {v['party']} days after the inspection of the kitchen.",
        ],
        f"The kitchen repair of {w} now {tail}",
        [
            f"The kitchen repair of {w} ends on {date(end)}.",
            f"The inspection of the kitchen of {w} is on {date(inspection)}.",
            f"The dinner party of {w} is on {date(party)}.",
        ],
        [
            (f"On which date does the kitchen repair of {w} end?", date(end)),
            (f"On which date is the inspection of the kitchen of {w}?", date(inspection)),
            (f"On which date is the dinner party of {w}?", date(party)),
        ],
        (f"On which date does the kitchen repair of {w} start?", date(v["start"])),
        (f"Which company does the kitchen repair of {w}?", v["firm"]),
    )


def class_days(w, v):
    oven = (v["weekday"] - 1) % 7
    clay = (oven - v["gap"]) % 7
    glaze = (clay - 1) % 7
    gap = "one day" if v["gap"] == 1 else "two days"
    tail = f"on {DAYS[v['weekday']]}, in room {v['room']}."
    return answers(
        [
            f"The pottery class of {w} is {tail}",
            f"{cap(w)} must reserve the oven one day before the pottery class.",
            f"{cap(w)} must buy the clay {gap} before the day of the oven reservation.",
            f"{cap(w)} must order the glaze one day before the day to buy the clay.",
        ],
        f"The pottery class of {w} is now {tail}",
        [
            f"{cap(w)} must reserve the oven on {DAYS[oven]} for the pottery class.",
            f"{cap(w)} must buy the clay on {DAYS[clay]} for the pottery class.",
            f"{cap(w)} must order the glaze on {DAYS[glaze]} for the pottery class.",
        ],
        [
            (f"On which day must {w} reserve the oven for the pottery class?", DAYS[oven]),
            (f"On which day must {w} buy the clay for the pottery class?", DAYS[clay]),
            (f"On which day must {w} order the glaze for the pottery class?", DAYS[glaze]),
        ],
        (f"On which day is the pottery class of {w}?", DAYS[v["weekday"]]),
        (f"In which room is the pottery class of {w}?", f"Room {v['room']}"),
    )


def sprint_capacity(w, v):
    capacity = v["engineers"] * v["points"]
    backlog = 120 * v["points"]
    sprints = backlog // capacity
    tail = f"has {v['engineers']} engineers, and the name of the team is {v['team']}."
    return answers(
        [
            f"The team of {w} {tail}",
            f"Each engineer of the team of {w} completes {v['points']} points in one sprint.",
            f"The backlog of the team of {w} has {backlog} points.",
            f"One sprint of the team of {w} takes {v['weeks']} weeks.",
        ],
        f"The team of {w} now {tail}",
        [
            f"The team of {w} completes {capacity} points in one sprint.",
            f"The team of {w} needs {sprints} sprints for the backlog.",
            f"The team of {w} needs {sprints * v['weeks']} weeks for the backlog.",
        ],
        [
            (f"How many points does the team of {w} complete in one sprint?", str(capacity)),
            (f"How many sprints does the team of {w} need for the backlog?", str(sprints)),
            (f"How many weeks does the team of {w} need for the backlog?", str(sprints * v["weeks"])),
        ],
        (f"How many engineers does the team of {w} have?", str(v["engineers"])),
        (f"What is the name of the team of {w}?", v["team"]),
    )


def reviewer(w, v):
    name, number, day, room = v["reviewer"], v["number"], v["weekday"], v["room"]
    tail = f"{name}, who works in the {v['office']} office."
    return answers(
        [
            f"The reviewer of the pull request of {w} is {tail}",
            f"The pull request of {w} has the number {number}.",
            f"The review meeting for the pull request of {w} is on {day}.",
            f"The review meeting for the pull request of {w} is in room {room}.",
        ],
        f"The reviewer of the pull request of {w} is now {tail}",
        [
            f"{cap(w)} must ask {name} to review pull request {number}.",
            f"{cap(w)} must invite {name} to the review meeting for pull request {number} on {day}.",
            f"{cap(w)} must book room {room} on {day} for the review meeting with {name}.",
        ],
        [
            (f"Which person must {w} ask to review the pull request?", name),
            (f"Which person must {w} invite to the review meeting for the pull request?", name),
            (f"With which person is the review meeting for which {w} must book a room?", name),
        ],
        (f"Who is the reviewer of the pull request of {w}?", name),
        (f"In which office does the reviewer of the pull request of {w} work?", v["office"]),
    )


def dinner_rice(w, v):
    total = v["guests"] * v["grams"]
    packs = total // v["pack"]
    tail = f"for {v['guests']} guests, and it starts at {v['start']}."
    return answers(
        [
            f"The dinner of {w} on Saturday is {tail}",
            f"{cap(w)} cooks {v['grams']} grams of rice for each guest of the dinner.",
            f"The rice that {w} buys for the dinner comes in packs of {v['pack']} grams.",
            f"One pack of the rice that {w} buys costs {v['cost']} euros.",
        ],
        f"The dinner of {w} on Saturday is now {tail}",
        [
            f"{cap(w)} needs {total} grams of rice for the dinner on Saturday.",
            f"{cap(w)} must buy {packs} packs of rice for the dinner on Saturday.",
            f"The rice for the dinner of {w} on Saturday costs {packs * v['cost']} euros.",
        ],
        [
            (f"How many grams of rice does {w} need for the dinner on Saturday?", f"{total} grams"),
            (f"How many packs of rice must {w} buy for the dinner on Saturday?", str(packs)),
            (f"How much does the rice for the dinner of {w} on Saturday cost?", f"{packs * v['cost']} euros"),
        ],
        (f"For how many guests is the dinner of {w} on Saturday?", str(v["guests"])),
        (f"At what time does the dinner of {w} on Saturday start?", v["start"]),
    )


def bus_tickets(w, v):
    tickets = 2 * v["days"]
    weekly = tickets * v["price"]
    tail = f"goes to the office on {v['days']} days each week, with the bus line {v['line']}."
    return answers(
        [
            f"{cap(w)} {tail}",
            f"{cap(w)} needs two bus tickets for each day at the office.",
            f"One bus ticket costs {v['price']} euros for {w}.",
            f"{cap(w)} plans the travel money for {v['weeks']} weeks.",
        ],
        f"{cap(w)} now {tail}",
        [
            f"{cap(w)} needs {tickets} bus tickets each week.",
            f"The bus tickets of {w} cost {weekly} euros each week.",
            f"{cap(w)} needs {weekly * v['weeks']} euros of travel money for {v['weeks']} weeks.",
        ],
        [
            (f"How many bus tickets does {w} need each week?", str(tickets)),
            (f"How much do the bus tickets of {w} cost each week?", f"{weekly} euros"),
            (f"How much travel money does {w} need for the weeks of the plan?", f"{weekly * v['weeks']} euros"),
        ],
        (f"On how many days each week does {w} go to the office?", str(v["days"])),
        (f"Which bus line does {w} use to go to the office?", f"Line {v['line']}"),
    )


def trip_pills(w, v):
    total = v["pills"] * v["days"]
    strips = total // v["strip"]
    tail = f"takes {v['pills']} vitamin pills each day, with {v['meal']}."
    return answers(
        [
            f"{cap(w)} {tail}",
            f"The hiking trip of {w} takes {v['days']} days.",
            f"The vitamin pills of {w} come in strips of {v['strip']} pills.",
            f"One strip of the vitamin pills of {w} costs {v['cost']} euros.",
        ],
        f"{cap(w)} now {tail}",
        [
            f"{cap(w)} needs {total} vitamin pills for the hiking trip.",
            f"{cap(w)} must pack {strips} strips of vitamin pills for the hiking trip.",
            f"The vitamin pills for the hiking trip of {w} cost {strips * v['cost']} euros.",
        ],
        [
            (f"How many vitamin pills does {w} need for the hiking trip?", str(total)),
            (f"How many strips of vitamin pills must {w} pack for the hiking trip?", str(strips)),
            (f"How much do the vitamin pills for the hiking trip of {w} cost?", f"{strips * v['cost']} euros"),
        ],
        (f"How many vitamin pills does {w} take each day?", str(v["pills"])),
        (f"With which meal does {w} take the vitamin pills?", v["meal"]),
    )


def template(name, texts, key, detail, values, extra, extra_values):
    """`key` is the value of the first fact that each conclusion uses. `detail` is a value
    of the first fact that no conclusion uses. Each list of `values` is a pair: the values
    of the scenarios, and the values of the distractors. `extra` gives a fact that no
    conclusion uses, with a question and its answer."""
    return {"name": name, "texts": texts, "key": key, "detail": detail, "values": values, "extra": extra, "extra_values": extra_values}


TEMPLATES = (
    template(
        "trip-city",
        trip_city,
        "city",
        "hall",
        {
            "city": (["Berlin", "Vienna", "Prague", "Madrid", "Lisbon", "Rome", "Oslo", "Dublin"], ["Hamburg", "Zurich", "Lyon", "Porto", "Milan", "Krakow"]),
            "hall": same(["Alpha", "Delta", "Sigma", "Omega"]),
            "date": same([20, 41, 75, 96, 110]),
            "friend": same(["Ben", "Carla", "Dmitri", "Elena"]),
        },
        lambda w, x, new: (f"The family vacation of {w} is {now(new)}on {x}.", f"On which island is the family vacation of {w}?", x),
        ["Crete", "Mallorca", "Sicily", "Corsica", "Madeira"],
    ),
    template(
        "flight-clock",
        flight_clock,
        "time",
        "gate",
        {
            "dest": (["Tokyo", "Cairo", "Toronto", "Lima", "Seoul"], ["Boston", "Dubai", "Nairobi", "Delhi"]),
            "time": ([600, 660, 720, 780, 840, 900, 960, 1020, 1080, 1140], [630, 750, 870, 990, 1110]),
            "gate": same(["A2", "B4", "C7", "D1"]),
            "before": same([2, 3]),
            "ride": same([30, 45, 60]),
            "ready": same([30, 45]),
        },
        lambda w, x, new: (f"The return flight of {w} {now(new)}leaves at {clock(x)}.", f"At what time does the return flight of {w} leave?", clock(x)),
        [420, 480, 540, 1260, 1320],
    ),
    template(
        "grocery-budget",
        grocery_budget,
        "week",
        "shop",
        {
            "week": ([60, 70, 80, 90, 100, 110, 120], [65, 75, 85, 95]),
            "shop": same(["Lido", "Marko", "Tempo"]),
            "weeks": same([4, 5, 6]),
            "spare": same([150, 200, 250, 300]),
            "more": same([80, 120, 160]),
        },
        lambda w, x, new: (f"The weekly budget of {w} for restaurants is {now(new)}{x} euros.", f"What is the weekly restaurant budget of {w}?", f"{x} euros"),
        [40, 50, 55, 75, 95],
    ),
    template(
        "gym-contract",
        gym_contract,
        "fee",
        "gym",
        {
            "fee": ([20, 30, 40, 50, 60], [25, 35, 45, 55]),
            "gym": same(["Atlas", "Vita", "Pulse"]),
            "months": same([6, 12, 18]),
            "spare": same([40, 60, 80, 100]),
            "ticket": same([5, 10]),
        },
        lambda w, x, new: (f"The yoga class of {w} {now(new)}costs {x} euros each month.", f"How much does the yoga class of {w} cost each month?", f"{x} euros"),
        [15, 28, 32, 48],
    ),
    template(
        "hourly-pay",
        hourly_pay,
        "rate",
        "payday",
        {
            "rate": ([12, 14, 15, 16, 18, 20], [13, 17, 19]),
            "payday": same(["Monday", "Wednesday", "Friday"]),
            "hours": same([10, 15, 20]),
            "weeks": same([8, 10, 12]),
            "laptop": same([600, 700, 800]),
        },
        lambda w, x, new: (f"The rent of the room of {w} is {now(new)}{x} euros each month.", f"What is the monthly rent of the room of {w}?", f"{x} euros"),
        [300, 350, 400, 450],
    ),
    template(
        "repair-dates",
        repair_dates,
        "start",
        "firm",
        {
            "start": ([7, 14, 21, 28, 35, 42, 49], [10, 24, 38]),
            "firm": same(["Kern", "Lund", "Meyer"]),
            "days": same([10, 12, 15]),
            "wait": same([3, 5, 7]),
            "party": same([4, 6, 8]),
        },
        lambda w, x, new: (f"The car inspection of {w} is {now(new)}on {date(x)}.", f"On which date is the car inspection of {w}?", date(x)),
        [5, 12, 19, 26, 33],
    ),
    template(
        "class-days",
        class_days,
        "weekday",
        "room",
        {
            "weekday": ([2, 3, 4, 5, 6], [0, 1]),
            "room": same(["2", "5", "8"]),
            "gap": same([1, 2]),
        },
        lambda w, x, new: (f"The swim class of {w} is {now(new)}on {DAYS[x]}.", f"On which day is the swim class of {w}?", DAYS[x]),
        [0, 1, 2, 3, 4],
    ),
    template(
        "sprint-capacity",
        sprint_capacity,
        "engineers",
        "team",
        {
            "engineers": ([4, 5, 6, 8, 10], [3, 7, 9]),
            "team": same(["Falcon", "Otter", "Maple"]),
            "points": same([5, 10]),
            "weeks": same([2, 3]),
        },
        lambda w, x, new: (f"The support group of {w} {now(new)}has {x} agents.", f"How many agents does the support group of {w} have?", str(x)),
        [2, 3, 7, 9],
    ),
    template(
        "reviewer",
        reviewer,
        "reviewer",
        "office",
        {
            "reviewer": (["Anna", "Boris", "Chloe", "Dana", "Emil", "Farah"], ["Greta", "Hugo", "Ines"]),
            "office": same(["Oslo", "Turin", "Leeds"]),
            "number": same([412, 538, 677]),
            "weekday": same(["Tuesday", "Wednesday", "Thursday"]),
            "room": same(["R1", "R4", "R6"]),
        },
        lambda w, x, new: (f"The mentor of {w} is {now(new)}{x}.", f"Who is the mentor of {w}?", x),
        ["Jonas", "Kira", "Luca", "Mona"],
    ),
    template(
        "dinner-rice",
        dinner_rice,
        "guests",
        "start",
        {
            "guests": ([10, 20, 30, 40, 50], [15, 25, 35]),
            "start": same(["18:00", "19:00", "20:00"]),
            "grams": same([50, 100]),
            "pack": same([250, 500]),
            "cost": same([2, 3, 4]),
        },
        lambda w, x, new: (f"The lunch of {w} on Sunday is {now(new)}for {x} guests.", f"For how many guests is the lunch of {w} on Sunday?", str(x)),
        [4, 6, 8, 12],
    ),
    template(
        "bus-tickets",
        bus_tickets,
        "days",
        "line",
        {
            "days": ([2, 3, 4, 5], [6, 7]),
            "line": same(["12", "27", "40"]),
            "price": same([2, 3, 4]),
            "weeks": same([4, 6, 8]),
        },
        lambda w, x, new: (f"{cap(w)} {now(new)}goes to the gym on {x} days each week.", f"On how many days each week does {w} go to the gym?", str(x)),
        [2, 3, 4, 5],
    ),
    template(
        "trip-pills",
        trip_pills,
        "pills",
        "meal",
        {
            "pills": ([2, 3, 4, 5, 6], [7, 8, 9]),
            "meal": same(["breakfast", "lunch", "dinner"]),
            "days": same([10, 20, 30]),
            "strip": same([5, 10]),
            "cost": same([2, 3, 4]),
        },
        lambda w, x, new: (f"{cap(w)} {now(new)}takes {x} drops of cough medicine each day.", f"How many drops of cough medicine does {w} take each day?", str(x)),
        [10, 15, 20, 25],
    ),
)
